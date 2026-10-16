//! 会议纪要生成：OpenAI 兼容接口，长文案自动 map-reduce 分块。

use crate::config::{AppConfig, Provider};
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::task::JoinSet;

/// 每块转写文案的字数上限（按字符计）。取较保守的值以兼容 8k 上下文的小模型。
pub const CHUNK_SIZE: usize = 6000;

/// 默认的会议纪要提示词。
///
/// 用户可以在设置里改；改了就按用户的来（见 `AppConfig::summary_prompt`）。
/// **转写正文由程序追加在提示词之后**，所以这里不要写占位符。
pub const DEFAULT_SUMMARY_PROMPT: &str = "你是一名专业的中文会议纪要助理。请阅读下面的会议转写内容，整理成一份结构化的 Markdown 会议纪要。\n\n\
要求：\n\
1. 只依据转写内容整理，不要编造或推测原文没有的信息。\n\
2. 使用简体中文，Markdown 格式。\n\
3. 必须且只包含以下三个二级标题，按此顺序：\n## 会议结论\n## 待办事项\n## 待确认事项\n\
4. “会议结论”列出会议达成的决定与共识；“待办事项”列出需跟进的任务，尽量包含负责人和截止时间（若原文提到）；“待确认事项”列出尚未确定、需后续确认的问题。\n\
5. 若某一节没有对应内容，写“无”。\n\
6. 不要输出与纪要无关的解释或客套话。";

/// 每块要点提取的最大输出 token。
const MAP_MAX_TOKENS: u32 = 1024;
/// 最终纪要的最大输出 token。
const FINAL_MAX_TOKENS: u32 = 8192;

/// 摘要处理的阶段，用于向界面汇报进度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryStage {
    /// 文案较短，单次生成。
    SinglePass,
    /// 分块提取要点。
    Map,
    /// 汇总各块要点生成最终纪要。
    Reduce,
}

impl SummaryStage {
    /// 给界面看的中文名。
    pub fn label(self) -> &'static str {
        match self {
            SummaryStage::SinglePass => "生成中",
            SummaryStage::Map => "分段提取要点",
            SummaryStage::Reduce => "汇总成纪要",
        }
    }
}

/// 一次摘要调用的进度信息。
#[derive(Debug, Clone, Copy)]
pub struct SummaryProgress {
    pub stage: SummaryStage,
    pub current: usize,
    pub total: usize,
}

pub struct SummaryClient {
    client: Client,
    config: AppConfig,
}

impl SummaryClient {
    pub fn new(config: AppConfig) -> Self {
        Self {
            client: Client::new(),
            config,
        }
    }

    /// 生成会议纪要；文案较长时自动分块（map-reduce）。
    pub async fn generate_with_progress<F>(
        &self,
        transcript: &str,
        on_progress: F,
    ) -> Result<String>
    where
        F: Fn(SummaryProgress) + Send,
    {
        if self.config.api_key.trim().is_empty() {
            return Err(anyhow!("请先在设置中填写大模型 API Key"));
        }

        let chunks = chunk_transcript(transcript);
        if chunks.is_empty() {
            return Err(anyhow!("转写内容为空，无法生成会议纪要"));
        }

        // 文案不超过一块：单次生成。
        if chunks.len() == 1 {
            on_progress(SummaryProgress {
                stage: SummaryStage::SinglePass,
                current: 1,
                total: 1,
            });
            return complete(
                &self.client,
                &self.config,
                single_pass_prompt(effective_prompt(&self.config), &chunks[0]),
                FINAL_MAX_TOKENS,
            )
            .await;
        }

        // 逐块提取要点：滚动窗口并发，相邻请求之间至少间隔 interval 毫秒以遵守 RPM 限制。
        let total = chunks.len();
        let concurrency = self.config.summary_concurrency.clamp(1, total);
        let interval = Duration::from_millis(self.config.summary_interval_ms);
        let mut results: Vec<Option<String>> = (0..total).map(|_| None).collect();
        let mut set: JoinSet<Result<(usize, String)>> = JoinSet::new();
        let mut next = 0usize;
        let mut completed = 0usize;
        let mut started = 0usize;

        on_progress(SummaryProgress {
            stage: SummaryStage::Map,
            current: 0,
            total,
        });

        while completed < total {
            // 填满并发窗口；每次发起请求前先等待间隔。
            while set.len() < concurrency && next < total {
                if started > 0 {
                    tokio::time::sleep(interval).await;
                }
                started += 1;
                let index = next;
                next += 1;
                let prompt = map_prompt(&chunks[index], index + 1, total);
                let client = self.client.clone();
                let config = self.config.clone();
                set.spawn(async move {
                    let extract = complete(&client, &config, prompt, MAP_MAX_TOKENS)
                        .await
                        .with_context(|| format!("第 {}/{} 段关键信息提取失败", index + 1, total))?;
                    Ok((index, extract))
                });
            }

            match set.join_next().await {
                Some(Ok(Ok((index, extract)))) => {
                    results[index] = Some(extract);
                    completed += 1;
                    on_progress(SummaryProgress {
                        stage: SummaryStage::Map,
                        current: completed,
                        total,
                    });
                }
                // 任一块失败即中止；JoinSet 析构时会取消其余在途请求。
                Some(Ok(Err(error))) => return Err(error),
                Some(Err(join_error)) => return Err(anyhow!("摘要任务异常：{join_error}")),
                None => break,
            }
        }

        let extracts: Vec<String> = results
            .into_iter()
            .map(|value| value.unwrap_or_default())
            .collect();

        // 汇总生成最终纪要（输入已很小）。
        on_progress(SummaryProgress {
            stage: SummaryStage::Reduce,
            current: total,
            total,
        });
        complete(
            &self.client,
            &self.config,
            reduce_prompt(effective_prompt(&self.config), &extracts),
            FINAL_MAX_TOKENS,
        )
        .await
    }
}

/// 把设置里填的「接口地址」拼成真正的端点地址。
///
/// 那一栏本该只填 base（`https://host/v1`），但照抄别处文档时极易被填成**完整端点**
/// （`https://host/v1/chat/completions`）。直接再拼一次就成了
/// `.../chat/completions/chat/completions` → 服务端 404，而界面上只会显示
/// 「纪要生成失败」，根本看不出是地址重复了。所以这里容忍两种写法。
fn endpoint_url(base: &str, path: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    let path = path.trim_matches('/');
    if base.ends_with(path) {
        base.to_string()
    } else {
        format!("{base}/{path}")
    }
}

/// 单次请求，返回模型输出的文本。
async fn complete(
    client: &Client,
    config: &AppConfig,
    prompt: String,
    max_tokens: u32,
) -> Result<String> {
    let response = match config.provider {
        Provider::OpenAiCompatible => {
            client
                .post(endpoint_url(&config.api_base_url, "chat/completions"))
                .bearer_auth(&config.api_key)
                .json(&json!({
                    "model": config.model_name,
                    "messages": [{"role": "user", "content": prompt}],
                    "temperature": 0.2
                }))
                .send()
                .await?
        }
        Provider::Anthropic => {
            client
                .post(endpoint_url(&config.api_base_url, "messages"))
                .header("x-api-key", &config.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&json!({
                    "model": config.model_name,
                    "max_tokens": max_tokens,
                    "messages": [{"role": "user", "content": prompt}]
                }))
                .send()
                .await?
        }
    };
    let status = response.status();
    let body: Value = response.json().await.context("摘要 API 返回了无效 JSON")?;
    if !status.is_success() {
        return Err(anyhow!("摘要 API 请求失败 ({status}): {body}"));
    }
    let text = match config.provider {
        Provider::OpenAiCompatible => body["choices"][0]["message"]["content"].as_str(),
        Provider::Anthropic => body["content"][0]["text"].as_str(),
    }
    .ok_or_else(|| anyhow!("摘要 API 返回中没有找到文本内容"))?;
    Ok(text.to_string())
}

/// 把转写文案按字符切成若干块，优先在行（片段）边界断开。
pub fn chunk_transcript(transcript: &str) -> Vec<String> {
    let transcript = transcript.trim();
    if transcript.is_empty() {
        return Vec::new();
    }

    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;

    for line in transcript.lines() {
        let line_len = line.chars().count();

        // 单行本身超长：先把已积累的块落盘，再按字符硬切。
        if line_len > CHUNK_SIZE {
            if !current.is_empty() {
                chunks.push(std::mem::take(&mut current));
                current_len = 0;
            }
            chunks.extend(split_by_chars(line, CHUNK_SIZE));
            continue;
        }

        // 加上换行符会超限就先落盘。
        if current_len > 0 && current_len + 1 + line_len > CHUNK_SIZE {
            chunks.push(std::mem::take(&mut current));
            current_len = 0;
        }
        if !current.is_empty() {
            current.push('\n');
            current_len += 1;
        }
        current.push_str(line);
        current_len += line_len;
    }

    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// 把超长单行按字符硬切成若干段，避免切断多字节字符。
fn split_by_chars(line: &str, size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut count = 0usize;
    for ch in line.chars() {
        buf.push(ch);
        count += 1;
        if count == size {
            out.push(std::mem::take(&mut buf));
            count = 0;
        }
    }
    if !buf.is_empty() {
        out.push(buf);
    }
    out
}

/// 取实际要用的提示词：用户没填（或只填了空白）就退回内置默认，
/// 免得把空提示词发给模型、让它自由发挥。
fn effective_prompt(config: &AppConfig) -> &str {
    if config.summary_prompt.trim().is_empty() {
        DEFAULT_SUMMARY_PROMPT
    } else {
        &config.summary_prompt
    }
}

/// 文案较短、单次生成纪要的提示词：用户提示词 + 转写正文。
fn single_pass_prompt(instruction: &str, chunk: &str) -> String {
    format!("{instruction}\n\n会议转写内容：\n{chunk}")
}

/// 分块时每块提取要点的提示词。
///
/// 这一步是 map-reduce 的内部环节，不是"生成纪要的提示词"，所以**不受用户配置影响** ——
/// 它只负责把长文案压缩成要点，最终成文交给 `reduce_prompt`（那里才用用户的提示词）。
fn map_prompt(chunk: &str, index: usize, total: usize) -> String {
    format!(
        "你是一名中文会议纪要助理。下面是一段会议转写的片段（第 {index}/{total} 段）。\n\
请从这段内容中提取关键信息，供后续汇总成完整会议纪要使用。\n\n\
要求：\n\
1. 只依据片段内容，不要编造。\n\
2. 使用简体中文，用简洁的要点列表。\n\
3. 分别提取以下三类（没有则省略该类）：\n\
- 讨论要点与结论：会议中提到的决定、共识、结论\n\
- 待办事项：需要跟进的任务（含负责人、时间，若片段中有）\n\
- 待确认事项：尚未确定、需要确认的问题\n\
4. 忽略寒暄、口头语和与会议主题无关的内容。\n\n\
片段内容：\n{chunk}"
    )
}

/// 汇总各块要点、生成最终纪要的提示词：用户提示词 + 各片段要点。
fn reduce_prompt(instruction: &str, extracts: &[String]) -> String {
    let joined = extracts
        .iter()
        .enumerate()
        .map(|(index, extract)| format!("【片段 {}】\n{}", index + 1, extract))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!("{instruction}\n\n各片段关键信息：\n{joined}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_transcript_is_single_chunk() {
        assert_eq!(
            chunk_transcript("大家好\n开始会议"),
            vec!["大家好\n开始会议".to_string()]
        );
    }

    #[test]
    fn empty_transcript_yields_no_chunks() {
        assert!(chunk_transcript("").is_empty());
        assert!(chunk_transcript("   \n  ").is_empty());
    }

    #[test]
    fn splits_on_line_boundaries() {
        let line = "一".repeat(4000);
        let text = format!("{line}\n{line}");
        let chunks = chunk_transcript(&text);
        assert_eq!(chunks.len(), 2);
        assert!(chunks.iter().all(|c| c.chars().count() <= CHUNK_SIZE));
    }

    #[test]
    fn splits_overlong_single_line_by_chars() {
        let line = "字".repeat(CHUNK_SIZE * 2 + 5);
        let chunks = chunk_transcript(&line);
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|c| c.chars().count() <= CHUNK_SIZE));
        assert_eq!(chunks.join(""), line);
    }

    #[test]
    fn keeps_multibyte_intact() {
        let line = "汉".repeat(CHUNK_SIZE);
        let chunks = chunk_transcript(&line);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].chars().count(), CHUNK_SIZE);
    }

    #[test]
    fn a_blank_prompt_falls_back_to_the_builtin_default() {
        let mut config = AppConfig::default();
        config.summary_prompt = "   \n\t ".into();
        assert_eq!(effective_prompt(&config), DEFAULT_SUMMARY_PROMPT);
    }

    #[test]
    fn a_custom_prompt_is_used_verbatim() {
        let mut config = AppConfig::default();
        config.summary_prompt = "只要三条要点，用日语。".into();
        assert_eq!(effective_prompt(&config), "只要三条要点，用日语。");
    }

    #[test]
    fn the_final_prompts_carry_the_instruction_then_the_body() {
        // 短文案：提示词 + 转写正文
        let single = single_pass_prompt("只要三条要点。", "大家好，开始会议");
        assert!(single.starts_with("只要三条要点。"));
        assert!(single.contains("会议转写内容：\n大家好，开始会议"));

        // 长文案：提示词 + 各片段要点
        let reduce = reduce_prompt(
            "只要三条要点。",
            &["要点一".to_string(), "要点二".to_string()],
        );
        assert!(reduce.starts_with("只要三条要点。"));
        assert!(reduce.contains("【片段 1】\n要点一"));
        assert!(reduce.contains("【片段 2】\n要点二"));
    }

    /// 「接口地址」被填成完整端点时不能再拼一次 —— 否则 404。
    #[test]
    fn does_not_double_the_endpoint_path() {
        assert_eq!(
            endpoint_url("https://host/v1", "chat/completions"),
            "https://host/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url("https://host/v1/", "chat/completions"),
            "https://host/v1/chat/completions"
        );
        // 用户照抄文档填成完整端点的两种常见写法
        assert_eq!(
            endpoint_url("https://host/v1/chat/completions", "chat/completions"),
            "https://host/v1/chat/completions"
        );
        assert_eq!(
            endpoint_url("  https://host/v1/chat/completions/  ", "chat/completions"),
            "https://host/v1/chat/completions"
        );
        // 没有版本段、直接给域名也要能拼
        assert_eq!(
            endpoint_url("https://host", "chat/completions"),
            "https://host/chat/completions"
        );
        // Anthropic 走另一条路径，同理
        assert_eq!(
            endpoint_url("https://api.anthropic.com/v1/messages", "messages"),
            "https://api.anthropic.com/v1/messages"
        );
    }
}
