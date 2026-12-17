//! 会议纪要生成：OpenAI 兼容接口，长文案自动 map-reduce 分块。

use crate::config::{AppConfig, Provider};
use crate::logging;
use anyhow::{anyhow, Context, Result};
use reqwest::Client;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

/// 每块转写文案的字数上限（按字符计）。取较保守的值以兼容 8k 上下文的小模型。
///
/// **段数不是固定值**，它由内容长度除出来：6 万字的转写 ≈ 10 段，1.2 万字 ≈ 2 段。
/// 6000 个汉字约 4000～6000 token 输入，现代模型的上下文都放得下，
/// 同时又足够长，不会把上下文切得太碎导致要点丢失。
pub const CHUNK_SIZE: usize = 6000;

/// 单次请求的总超时。
///
/// 不设的话 `reqwest` 默认**永不超时** —— 服务端挂住（或代理吞掉连接）时界面会一直
/// 转圈，用户既等不到结果也看不到任何错误。这正是「有时失败但没有任何提示」的成因之一。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
/// 建连超时，比总超时短得多：连不上要尽快报错，别耗满 5 分钟。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// 默认的会议纪要提示词。
///
/// 用户可以在设置里改；改了就按用户的来（见 `AppConfig::summary_prompt`）。
/// **转写正文由程序追加在提示词之后**，所以这里不要写占位符。
/// 内置的纪要 / 总结提示词。
///
/// **必须能处理「不是会议」的音频**。用户丢进来的往往是课程、演讲、播客、口述文稿，
/// 而早期版本只认会议格式（三个小节全是「无」），模型就真的回三个「无」——
/// 用户看到的是「跑完了但什么都没生成」，根本分不清是模型偷懒还是内容不值得总结。
///
/// 现在由模型先判断体裁，再走两套格式之一，总有一套能输出实质内容。
pub const DEFAULT_SUMMARY_PROMPT: &str = "你是一名专业的中文会议纪要与内容总结助理。请阅读下面的一段录音转写，整理成一份 Markdown 总结。\n\n\
第一步：先判断这段内容是不是一场会议（多方讨论、有决定、有待办）。\n\
- 是会议 → 按「会议纪要」格式输出。\n\
- 不是会议（课程、演讲、访谈、播客、口述文稿等）→ 按「内容总结」格式输出。\n\n\
【会议纪要】必须且只包含以下三个二级标题，按此顺序：\n## 会议结论\n## 待办事项\n## 待确认事项\n\
“会议结论”列出会议达成的决定与共识；“待办事项”列出需跟进的任务，尽量包含负责人和截止时间（若原文提到）；“待确认事项”列出尚未确定、需后续确认的问题。\n\n\
【内容总结】必须且只包含以下两个二级标题，按此顺序：\n## 主要内容\n## 要点\n\
“主要内容”用两三句话说清这段内容讲了什么；“要点”逐条列出关键信息，保留原文的事实、数字与名称。\n\n\
两种格式都要遵守：\n\
1. 只依据转写内容整理，不要编造或推测原文没有的信息。\n\
2. 使用简体中文，Markdown 格式。\n\
3. 某一节确实没有可写的内容才写“无”；不要把本该有内容的一节写成“无”。\n\
4. 不要输出与总结无关的解释或客套话。";

/// 汇总阶段的输入上限（字符）。
///
/// 片段的要点全堆进最终请求时，如果总量太大就可能撑爆模型上下文。
/// 超过这个值先做一轮「合并」把要点压短，再进最终成文。
///
/// 定在 24000：10 段要点（每段约 1500 字）是 15000，正常情况不会触发；
/// 只有真的超长（几十段）才多跑一轮。
const REDUCE_INPUT_CHARS: usize = 24_000;

/// 每轮合并多少个片段要点。
const MERGE_GROUP: usize = 4;

/// 劈半的最小粒度：比这个还短就不再往下劈 ——
/// 几百字的片段不可能「因为太长而写不出来」，再劈只会无限递归。
const MIN_SPLIT_CHARS: usize = 800;
/// 递归层数保险。正常情况下由 `MIN_SPLIT_CHARS` 兜住（6000→3000→1500→750 就停了）。
const MAX_SPLIT_DEPTH: usize = 6;

/// 输出上限的下限保护：用户把参数填成 0 或很小的值时，至少给模型留点空间。
const MIN_MAX_TOKENS: u32 = 256;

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
        // 显式配超时：默认的 reqwest 客户端没有任何超时，一旦服务端不响应，
        // 界面就会永远停在「正在生成会议纪要…」。
        let client = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_else(|_| Client::new());
        Self { client, config }
    }

    /// 生成会议纪要；文案较长时自动分块（map-reduce）。
    pub async fn generate_with_progress<F>(
        &self,
        transcript: &str,
        reference: &str,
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

        logging::info(format!(
            "生成纪要：转写 {} 字符 → {} 块（并发 {} / 间隔 {}ms / 提示词 {} 字符 / 参考文档 {} 字符）",
            transcript.chars().count(),
            chunks.len(),
            self.config.summary_concurrency,
            self.config.summary_interval_ms,
            effective_prompt(&self.config).chars().count(),
            reference.chars().count(),
        ));

        // 文案不超过一块：单次生成。
        if chunks.len() == 1 {
            on_progress(SummaryProgress {
                stage: SummaryStage::SinglePass,
                current: 1,
                total: 1,
            });
            return self
                .finalize(
                    single_pass_prompt(effective_prompt(&self.config), &chunks[0], reference),
                    transcript.chars().count(),
                    "单次",
                )
                .await;
        }

        // 逐块提取要点：滚动窗口并发，相邻请求之间至少间隔 interval 毫秒以遵守 RPM 限制。
        let total = chunks.len();
        let concurrency = self.config.summary_concurrency.clamp(1, total);
        let interval = Duration::from_millis(self.config.summary_interval_ms);
        let mut results: Vec<Option<String>> = (0..total).map(|_| None).collect();
        let mut set: JoinSet<(usize, String, usize)> = JoinSet::new();
        let mut next = 0usize;
        let mut completed = 0usize;
        let mut started = 0usize;
        // 劈到最小粒度仍失败的子块数（正常情况下是 0）
        let mut lost_pieces = 0usize;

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
                let text = chunks[index].clone();
                let label = format!("第 {}/{} 段", index + 1, total);
                let client = self.client.clone();
                let config = self.config.clone();
                set.spawn(async move {
                    // 失败不放弃这一块：`extract_chunk` 会劈半重试，
                    // 把「少一段内容」的概率压到极低。
                    let (extract, lost) =
                        extract_chunk(&client, &config, &text, &label, 0).await;
                    (index, extract, lost)
                });
            }

            match set.join_next().await {
                Some(Ok((index, extract, lost))) => {
                    results[index] = Some(extract);
                    lost_pieces += lost;
                    completed += 1;
                    on_progress(SummaryProgress {
                        stage: SummaryStage::Map,
                        current: completed,
                        total,
                    });
                }
                Some(Err(join_error)) => return Err(anyhow!("摘要任务异常：{join_error}")),
                None => break,
            }
        }

        let extracts: Vec<String> = results
            .into_iter()
            .flatten()
            .filter(|value| !value.trim().is_empty())
            .collect();
        if extracts.is_empty() {
            return Err(anyhow!("所有分段都没有提取到内容，无法生成纪要（详见日志）"));
        }
        if lost_pieces > 0 {
            logging::warn(format!(
                "有 {lost_pieces} 处内容劈到最小粒度仍未提取成功，纪要会缺这部分"
            ));
        }

        // 片段要点太多时先合并压短，否则最终请求可能撑爆模型上下文。
        let extracts = self.condense(extracts).await?;

        // 汇总生成最终纪要。
        on_progress(SummaryProgress {
            stage: SummaryStage::Reduce,
            current: total,
            total,
        });
        let label = format!("map-reduce {total} 块");
        let mut markdown = self
            .finalize(
                reduce_prompt(effective_prompt(&self.config), &extracts, reference),
                transcript.chars().count(),
                &label,
            )
            .await?;

        // 真的丢了内容就明说，别让用户以为这份纪要是完整的。
        if lost_pieces > 0 {
            markdown.push_str(&format!(
                "\n\n---\n\n> ⚠️ 有 {lost_pieces} 处内容未能提取，本纪要可能不完整。详情见日志。"
            ));
        }
        Ok(markdown)
    }

    /// 把片段要点压到 [`REDUCE_INPUT_CHARS`] 以内。
    ///
    /// 一轮轮把相邻的若干个要点合并成一段，直到总量达标或只剩一段。
    /// 每轮至少缩到 1/[`MERGE_GROUP`]，所以一定会收敛。
    ///
    /// 正常长度（10 段左右）根本不会进来 —— 只有几十段的超长音频才会多跑一轮。
    async fn condense(&self, mut extracts: Vec<String>) -> Result<Vec<String>> {
        let mut round = 0;
        loop {
            let total_chars: usize = extracts.iter().map(|item| item.chars().count()).sum();
            if total_chars <= REDUCE_INPUT_CHARS || extracts.len() <= 1 {
                return Ok(extracts);
            }
            round += 1;
            logging::info(format!(
                "要点共 {total_chars} 字符，超过汇总上限 {REDUCE_INPUT_CHARS}，第 {round} 轮合并"
            ));
            let max_tokens = self.config.summary_max_tokens.max(MIN_MAX_TOKENS);
            let groups: Vec<Vec<String>> = extracts
                .chunks(MERGE_GROUP)
                .map(|group| group.to_vec())
                .collect();
            // 单条的组不用请求，直接进结果；其余并发合并。
            let mut merged: Vec<Option<String>> = groups
                .iter()
                .map(|group| (group.len() == 1).then(|| group[0].clone()))
                .collect();
            let pending: Vec<usize> = (0..groups.len())
                .filter(|index| groups[*index].len() > 1)
                .collect();

            // 合并请求之间没有依赖，可以并行 —— 串行是对超长会议最没道理的等待。
            // 仍按 `summary_concurrency` 限流、按 `summary_interval_ms` 错开，
            // 和 map 阶段用同一套规则，不会额外撞服务商的 RPM。
            let concurrency = self.config.summary_concurrency.clamp(1, pending.len().max(1));
            let interval = Duration::from_millis(self.config.summary_interval_ms);
            let mut set: JoinSet<(usize, Result<String>)> = JoinSet::new();
            let mut next = 0usize;
            let mut completed = 0usize;
            let mut started = 0usize;

            while completed < pending.len() {
                while set.len() < concurrency && next < pending.len() {
                    if started > 0 {
                        tokio::time::sleep(interval).await;
                    }
                    started += 1;
                    let index = pending[next];
                    next += 1;
                    let prompt = merge_prompt(&groups[index]);
                    let client = self.client.clone();
                    let config = self.config.clone();
                    set.spawn(async move {
                        let text = complete(&client, &config, prompt, max_tokens).await;
                        (index, text)
                    });
                }

                match set.join_next().await {
                    Some(Ok((index, Ok(text)))) => {
                        merged[index] = Some(text);
                        completed += 1;
                    }
                    Some(Ok((_, Err(error)))) => {
                        return Err(error).with_context(|| format!("第 {round} 轮要点合并失败"));
                    }
                    Some(Err(join_error)) => {
                        return Err(anyhow!("要点合并任务异常：{join_error}"));
                    }
                    None => break,
                }
            }

            extracts = merged
                .into_iter()
                .enumerate()
                .map(|(index, text)| {
                    text.unwrap_or_else(|| {
                        // 理论上不会发生：每个组要么预填、要么在循环里被填上。
                        // 真发生了就退回原文，宁可长一点也不要少内容。
                        groups[index].join("
")
                    })
                })
                .collect();
        }
    }

    /// 最终成文：请求 → 「太短就重试一次」→ 去掉首尾空白。
    ///
    /// 三件事都是被真实问题逼出来的：
    ///
    /// - **重试**：同一段 4705 字符的转写，第一次模型回了 34 字符
    ///   （三个小节全是「无」），隔一分钟原样重试就正常出 1610 字符。
    ///   这不是我们的 bug，是服务端的不确定性 —— 但用户看到的就是「跑完了没有内容」。
    /// - **trim**：模型经常在开头带两三个空行，详情页是 `<pre>`，会原样显示出来，
    ///   看起来就像「纪要没顶格」。
    /// - **空结果报错**：绝不能把空字符串当成功写进 `summary.md`。
    async fn finalize(
        &self,
        prompt: String,
        transcript_chars: usize,
        label: &str,
    ) -> Result<String> {
        let started = Instant::now();
        let max_tokens = self.config.summary_max_tokens.max(MIN_MAX_TOKENS);
        let mut markdown =
            complete(&self.client, &self.config, prompt.clone(), max_tokens).await?;

        if looks_empty(&markdown, transcript_chars) {
            logging::warn(format!(
                "纪要正文异常短（{} 字符，转写 {transcript_chars} 字符），重试一次；\
                 首次返回：{}",
                markdown.trim().chars().count(),
                logging::snippet(&markdown, 50),
            ));
            markdown = complete(&self.client, &self.config, prompt, max_tokens).await?;
        }

        let markdown = markdown.trim().to_string();
        if markdown.is_empty() {
            return Err(anyhow!("模型返回了空内容"));
        }
        logging::info(format!(
            "生成纪要完成（{label}）：{:.1}s，{} 字符",
            started.elapsed().as_secs_f64(),
            markdown.chars().count()
        ));
        Ok(markdown)
    }

    /// 按用户的对话要求修订当前纪要（不是从零重新生成）。
    ///
    /// 上下文 = 当前纪要 + 转写原文 + 可选会议背景资料，只按用户要求改动；
    /// 返回修订后的完整 Markdown，由调用方落盘（旧版本照常归档）。
    pub async fn refine(
        &self,
        current_summary: &str,
        transcript: &str,
        reference: &str,
        instruction: &str,
        history: &[crate::adjustments::Turn],
    ) -> Result<String> {
        if self.config.api_key.trim().is_empty() {
            return Err(anyhow!("请先在设置中填写大模型 API Key"));
        }
        let prompt = refine_prompt(instruction, current_summary, transcript, reference, history);
        let max_tokens = self.config.summary_max_tokens.max(MIN_MAX_TOKENS);
        logging::info(format!(
            "调整纪要：要求 {} 字符，当前纪要 {} 字符，转写 {} 字符，背景资料 {} 字符",
            instruction.chars().count(),
            current_summary.chars().count(),
            transcript.chars().count(),
            reference.chars().count(),
        ));
        let started = Instant::now();
        let markdown = complete(&self.client, &self.config, prompt, max_tokens).await?;
        let markdown = markdown.trim().to_string();
        if markdown.is_empty() {
            return Err(anyhow!("模型返回了空内容"));
        }
        logging::info(format!(
            "调整纪要完成：{:.1}s，{} 字符",
            started.elapsed().as_secs_f64(),
            markdown.chars().count()
        ));
        Ok(markdown)
    }
}

/// 转写正文达到这个长度，才认为「纪要不该只有几十个字」。
const SUBSTANTIAL_TRANSCRIPT_CHARS: usize = 1000;
/// 短于这个字数的纪要，在一段长转写面前基本就是空壳。
const SUSPICIOUS_SUMMARY_CHARS: usize = 80;

/// 这次返回是不是「空壳」：转写很长，纪要却短得离谱。
///
/// 只做一次重试，不做无限重试 —— 模型要是真的认为没内容可写，
/// 重试也救不回来，只会让用户多等一遍。
fn looks_empty(markdown: &str, transcript_chars: usize) -> bool {
    markdown.trim().chars().count() < SUSPICIOUS_SUMMARY_CHARS
        && transcript_chars >= SUBSTANTIAL_TRANSCRIPT_CHARS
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
///
/// 这一步是「纪要有时失败但界面上什么都没说」的关键路径，所以每个失败分支都要
/// **既写日志、又给出能看懂的报错**：请求地址、HTTP 状态码、响应体前若干字节都会落盘。
async fn complete(
    client: &Client,
    config: &AppConfig,
    prompt: String,
    max_tokens: u32,
) -> Result<String> {
    let provider = provider_label(&config.provider);
    let url = match config.provider {
        Provider::OpenAiCompatible => endpoint_url(&config.api_base_url, "chat/completions"),
        Provider::Anthropic => endpoint_url(&config.api_base_url, "messages"),
    };
    logging::info(format!(
        "纪要请求：{provider} url={url} model={} max_tokens={max_tokens} \
         提示词={} 字符 api_key={}",
        config.model_name,
        prompt.chars().count(),
        logging::redact(&config.api_key),
    ));

    let started = Instant::now();
    let sent = match config.provider {
        Provider::OpenAiCompatible => {
            client
                .post(&url)
                .bearer_auth(&config.api_key)
                .json(&json!({
                    "model": config.model_name,
                    "messages": [{"role": "user", "content": prompt}],
                    // 纪要要的是稳定复述，不需要发挥。0 比 0.2 更可复现 ——
                    // 真实踩过：同一份转写、同样的提示词，0.2 下第一次回了
                    // 34 字符（三个小节全是「无」），重试就正常了。
                    "temperature": 0,
                    // 必须显式带上：不传时不少服务端会套用一个很小的默认值，
                    // 纪要会被**悄悄截断甚至返回空正文**，而响应依旧是 200 ——
                    // 用户看到的就是「跑完了但什么都没生成」。
                    "max_tokens": max_tokens,
                }))
                .send()
                .await
        }
        Provider::Anthropic => {
            client
                .post(&url)
                .header("x-api-key", &config.api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&json!({
                    "model": config.model_name,
                    "max_tokens": max_tokens,
                    "messages": [{"role": "user", "content": prompt}]
                }))
                .send()
                .await
        }
    };
    let response = match sent {
        Ok(response) => response,
        Err(error) => {
            // 连不上 / 超时 / DNS 失败都走这里。URL 与原始错误只进日志：
            // 桌面上堆一整段 reqwest 的 source chain，用户看不出该改什么。
            logging::error(format!(
                "纪要请求失败（{provider} url={url}，{:.1}s）：{error}",
                started.elapsed().as_secs_f64()
            ));
            return Err(anyhow!("{}", transport_hint(&error)));
        }
    };

    let status = response.status();
    // 记下 Content-Type：判断「这到底是不是模型服务的响应」时，它是第一条线索
    // （HTML 页面 / text/plain 基本可以断定地址打到了别的东西上）。
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("(无)")
        .to_string();
    // 先拿原始文本再自己解析：失败响应往往不是合法 JSON（网关返回 HTML 错误页），
    // 直接 `response.json()` 会把「服务端说了什么」丢掉，只剩一句「无效 JSON」。
    let raw = match response.text().await {
        Ok(raw) => raw,
        Err(error) => {
            logging::error(format!("读取纪要响应失败（{status}）：{error}"));
            return Err(anyhow!("网络错误：响应读到一半连接断了"));
        }
    };
    let secs = started.elapsed().as_secs_f64();

    if !status.is_success() {
        let api_like = looks_like_api_error(&raw);
        logging::error(format!(
            "纪要 API 返回 {status}（{secs:.1}s，content-type={content_type}，\
             {}）：{}",
            if api_like {
                "响应像模型接口的错误"
            } else {
                "响应不像模型接口，地址可能不对"
            },
            logging::preview(&raw)
        ));
        return Err(anyhow!("{}", status_hint(status.as_u16(), api_like)));
    }

    let body: Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(error) => {
            let preview = logging::preview(&raw);
            logging::error(format!(
                "纪要 API 返回了无效 JSON（{status}，{secs:.1}s）：{error}；原文：{preview}"
            ));
            return Err(anyhow!(
                "响应不是合法的 JSON（HTTP {status}）：接口地址可能指到了网页而不是 API"
            ));
        }
    };

    // `finish_reason` 对排查很有用：`length` 说明被输出上限截断，
    // `stop` 说明模型自己认为写完了 —— 「为什么纪要只有 34 个字」看它就有线索。
    let finish_reason = body["choices"][0]["finish_reason"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let text = extract_text(&config.provider, &body).unwrap_or_default();
    if text.trim().is_empty() {
        logging::error(format!(
            "纪要 API 返回 {status} 但没有正文（finish_reason={finish_reason:?}，{secs:.1}s）：{}",
            logging::preview(&raw)
        ));
        return Err(anyhow!(
            "{}",
            empty_content_hint(&body, &finish_reason, max_tokens)
        ));
    }

    // 成功也记一小段正文开头。模型偶尔会回一段莫名其妙的东西
    // （整篇纪要三个小节全是「无」），不记下来事后完全查不出原因。
    //
    // 只记 **50 字**：够看出「模型是抽风了还是有实质内容」，又不至于把纪要原文
    // 抄进日志 —— 那既是噪音，也多一份没必要存在的副本。
    logging::info(format!(
        "纪要响应：{status} 耗时 {secs:.1}s，正文 {} 字符，finish_reason={finish_reason:?}；\
         开头：{}",
        text.chars().count(),
        logging::snippet(&text, 50),
    ));
    Ok(text)
}

/// 响应体像不像**大模型服务自己**给出的错误。
///
/// 这一步很关键：地址填错时，请求往往落到别的东西上（CDN、WAF、公司网关、
/// 甚至一个静态网页），它们照样返回 401 / 403 / 404。拿这些状态码直接说
/// 「你的 Key 没权限」是**误导** —— Key 可能是完全对的，只是根本没打到模型服务。
///
/// 认的是各家错误体的共同形状：
/// - OpenAI：`{"error": {"message": …, "type": …}}`
/// - Anthropic：`{"type": "error", "error": {...}}`
/// - 部分兼容实现：`{"error": "…"}` / `{"code": 401, "message": "…"}`
fn looks_like_api_error(raw: &str) -> bool {
    let trimmed = raw.trim_start();
    // HTML 错误页（nginx / Cloudflare / 门户）—— 直接排除
    if trimmed.starts_with('<') {
        return false;
    }
    let Ok(body) = serde_json::from_str::<Value>(trimmed) else {
        return false;
    };
    body.get("error").is_some() || body.get("type").and_then(Value::as_str) == Some("error")
}

/// 把 HTTP 状态码翻成一句「下一步该改什么」。
///
/// `api_like` 决定要不要把锅甩给 API Key —— 响应根本不像模型接口时，
/// 问题几乎一定出在**地址**上，而不是密钥。
///
/// 桌面端只显示这一句；状态码、响应体、最终 URL 全部进日志。
fn status_hint(status: u16, api_like: bool) -> String {
    // 认证/权限类：只有确认是模型服务返回的，才敢说是 Key 的问题。
    if matches!(status, 401 | 403) && !api_like {
        return format!(
            "请求被拒绝（HTTP {status}）：接口地址可能不对，或该地址被网关/WAF 拦截。\
             请检查「接口地址」"
        );
    }
    match status {
        // 不像模型接口的 400 / 404：问题几乎一定在地址上，不在参数。
        400 if !api_like => "请求被拒绝（HTTP 400）：接口地址可能不对".into(),
        404 if !api_like => {
            "找不到接口（HTTP 404）：请检查「接口地址」，常见原因是少写了 /v1".into()
        }
        404 => "找不到模型或接口：请检查「模型名」和「接口地址」（HTTP 404）".into(),
        400 => "请求被拒绝：接口地址或模型名可能不对（HTTP 400）".into(),
        401 => "认证失败：API Key 无效或已过期（HTTP 401）".into(),
        403 => "无权限：这个 Key 没有访问该模型的权限（HTTP 403）".into(),
        408 => "请求超时（HTTP 408）".into(),
        413 => "转写内容太长，超出模型上限（HTTP 413）".into(),
        422 => "请求参数被拒绝：多半是模型名不对（HTTP 422）".into(),
        429 => "请求太频繁或额度不足，请稍后重试（HTTP 429）".into(),
        // 405 基本只会出现在「打到了别的服务」时 —— 模型端点不会拒绝 POST。
        405 => "接口地址不对：该地址不接受 POST 请求（HTTP 405）".into(),
        500..=599 if api_like => "大模型服务端出错，请稍后重试".into(),
        // 5xx 但不像模型接口：多半是网关在报错，地址或代理有问题
        500..=599 => "服务端出错（HTTP 5xx）：接口地址或代理可能有问题".into(),
        other if !api_like => {
            format!("请求失败（HTTP {other}）：接口地址可能不对，或该地址不是大模型接口")
        }
        other => format!("请求失败（HTTP {other}）"),
    }
}

/// 把 `reqwest` 的传输层错误翻成人话。
fn transport_hint(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "请求超时：网络太慢，或服务端长时间没有响应".into()
    } else if error.is_connect() {
        "网络错误：连不上大模型服务，请检查接口地址、网络或代理".into()
    } else if error.is_body() || error.is_decode() {
        "网络错误：连接被中断，没能读到完整响应".into()
    } else {
        "网络错误：请求没有完成".into()
    }
}

/// 从响应体里取正文。
///
/// OpenAI 兼容端点的 `content` 通常是字符串，但 Anthropic 一直是
/// `[{"type":"text","text":"…"}]` 这种数组，部分兼容实现（以及开了多模态的模型）
/// 也会跟着返回数组 —— 只认字符串会让这些端点永远拿不到内容。
fn extract_text(provider: &Provider, body: &Value) -> Option<String> {
    let value = match provider {
        Provider::OpenAiCompatible => &body["choices"][0]["message"]["content"],
        Provider::Anthropic => &body["content"],
    };
    if let Some(text) = value.as_str() {
        return Some(text.to_string());
    }
    let parts = value.as_array()?;
    let joined = parts
        .iter()
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("");
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

/// 「200 但没正文」时给用户一句能对症下药的话，而不是让他去猜。
fn empty_content_hint(body: &Value, finish_reason: &str, max_tokens: u32) -> String {
    if finish_reason == "length" {
        // 最常见的一类：会先输出推理过程的模型，把 token 全花在「想」上，
        // 正文一个字都没留下，而 finish_reason 仍是 length。
        return format!(
            "模型输出被上限截断（当前上限 {max_tokens} token），没有留下正文。\
             请到「设置 → 单次输出上限」把它调大（比如 16384），\
             或换一个输出上限更大的模型。"
        );
    }
    let message = &body["choices"][0]["message"];
    if message["reasoning_content"].as_str().is_some()
        || body["content"][0]["type"].as_str() == Some("thinking")
    {
        return "模型只返回了推理过程，没有正文。这类「推理模型」不适合生成纪要，\
                请在设置里换用普通对话模型。"
            .into();
    }
    "模型返回了空内容（HTTP 200 但没有正文）".into()
}

/// 日志里用的服务类型名。
fn provider_label(provider: &Provider) -> &'static str {
    match provider {
        Provider::OpenAiCompatible => "OpenAI 兼容",
        Provider::Anthropic => "Anthropic",
    }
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
///
/// 措辞刻意中立（「转写内容」而不是「会议转写内容」）—— 音频完全可能不是会议。
fn single_pass_prompt(instruction: &str, chunk: &str, reference: &str) -> String {
    format!(
        "{instruction}{}\n\n转写内容：\n{chunk}",
        reference_block(reference)
    )
}

/// 参考文档块：只在用户提供了文档时出现。
///
/// 明确限定用途：只用来校正转写里的同音字 / 专有名词写法与理解背景，
/// 不能拿参考文档里的内容当转写事实写进纪要（否则模型会编出没说过的话）。
fn reference_block(reference: &str) -> String {
    let trimmed = reference.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    format!(
        "\n\n参考背景资料（以下是本次会议要讨论的主题、背景或相关材料，由用户提供）：\n{trimmed}\n\n整理纪要时请结合这些背景资料理解会议内容，并优先采用资料中的准确用词（人名、产品名、术语、缩写等）来书写，自然修正转写中的同音字或错别字；但不要从参考背景资料中补充转写里没有提到的事实、结论或待办。"
    )
}

/// 分块时每块提取要点的提示词。
///
/// 这一步是 map-reduce 的内部环节，不是「生成纪要的提示词」，所以**不受用户配置影响** ——
/// 它只负责把长文案压缩成要点，最终成文交给 `reduce_prompt`（那里才用用户的提示词）。
///
/// 同样要兼容非会议内容：只认「决定 / 待办 / 待确认」的话，
/// 一段两小时的课程会被压成几句话都没有。
fn map_prompt(chunk: &str, label: &str) -> String {
    format!(
        "你是一名中文内容总结助理。下面是一段录音转写的片段（{label}）。\n\
请提取这段内容的关键信息，供后续汇总成一份完整的总结。\n\n\
要求：\n\
1. 只依据片段内容，不要编造。\n\
2. 使用简体中文，用简洁的要点列表。\n\
3. 如果这段是会议，保留其中的决定、共识、待办事项、待确认事项；\n\
   如果是课程、演讲、访谈等内容，保留主题、论点与关键信息。\n\
4. 保留原文的事实、数字与名称。\n\
5. 忽略寒暄、口头语和重复内容。\n\n\
片段内容：\n{chunk}"
    )
}

/// 把一段文案劈成两半，尽量在换行处断开（别把一句话劈成两截）。
///
/// 只在 `extract_chunk()` 的失败兜底里用。
fn split_in_half(text: &str) -> (String, String) {
    let total = text.chars().count();
    let mid = total / 2;
    let byte_mid = text
        .char_indices()
        .nth(mid)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len());
    // 优先用中点之前最后一个换行；没有就按字符硬切
    let byte_split = text[..byte_mid]
        .rfind('\n')
        .filter(|byte| *byte > 0)
        .unwrap_or(byte_mid);
    let (left, right) = text.split_at(byte_split);
    (left.trim().to_string(), right.trim().to_string())
}

/// 提取一段的要点；失败就**劈成两半再试**。
///
/// 为什么不直接跳过失败的段：跳过 = 纪要里少一块内容，而用户完全不知道。
/// 劈半之后每半更短、更容易成功，绝大多数情况能把内容救回来。
/// 真劈到最小粒度还失败，才计数 —— 最终纪要末尾会明确标出来，不静默丢。
///
/// 返回 `(提取到的要点, 彻底失败的子块数)`。
async fn extract_chunk(
    client: &Client,
    config: &AppConfig,
    text: &str,
    label: &str,
    depth: usize,
) -> (String, usize) {
    let max_tokens = config.summary_max_tokens.max(MIN_MAX_TOKENS);

    match complete(client, config, map_prompt(text, label), max_tokens).await {
        Ok(extract) => return (extract, 0),
        Err(error) => logging::warn(format!("{label} 提取失败：{error:#}")),
    }

    let chars = text.chars().count();
    if chars > MIN_SPLIT_CHARS && depth < MAX_SPLIT_DEPTH {
        let (left, right) = split_in_half(text);
        if !left.is_empty() && !right.is_empty() {
            logging::info(format!(
                "{label} 劈成两半重试（各约 {} 字符）",
                chars / 2
            ));
            let (a, failed_a) = Box::pin(extract_chunk(
                client,
                config,
                &left,
                &format!("{label}·前半"),
                depth + 1,
            ))
            .await;
            let (b, failed_b) = Box::pin(extract_chunk(
                client,
                config,
                &right,
                &format!("{label}·后半"),
                depth + 1,
            ))
            .await;
            return (
                format!("{a}\n{b}").trim().to_string(),
                failed_a + failed_b,
            );
        }
    }

    // 已经劈到最小粒度：再给一次机会，可能只是服务端抽了一下
    match complete(client, config, map_prompt(text, label), max_tokens).await {
        Ok(extract) => (extract, 0),
        Err(error) => {
            logging::error(format!("{label} 最终失败（{chars} 字符）：{error:#}"));
            (String::new(), 1)
        }
    }
}

/// 汇总各块要点、生成最终纪要的提示词：用户提示词 + 各片段要点。
/// 合并提示词：把相邻几段要点压成一段更短的要点。
///
/// 只在 `condense()` 里用 —— 片段多到要点总量超过汇总上限时，
/// 先把它们两两合并，避免最终请求撑爆模型上下文。
fn merge_prompt(group: &[String]) -> String {
    let joined = group
        .iter()
        .enumerate()
        .map(|(index, item)| format!("【要点 {}】\n{item}", index + 1))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!(
        "下面是同一份录音中相邻几段的内容要点。请把它们合并成一段更简洁的要点，\
保留其中的事实、数字、名称与结论，去掉重复内容。\n\
只输出合并后的要点，不要输出解释。\n\n{joined}"
    )
}

/// 汇总生成最终纪要的提示词：用户提示词 + 各片段要点。
fn reduce_prompt(instruction: &str, extracts: &[String], reference: &str) -> String {
    let joined = extracts
        .iter()
        .enumerate()
        .map(|(index, extract)| format!("【片段 {}】\n{}", index + 1, extract))
        .collect::<Vec<_>>()
        .join("\n\n");
    format!(
        "{instruction}{}\n\n各片段关键信息：\n{joined}",
        reference_block(reference)
    )
}

/// 对话调整纪要时附带的转写长度上限，避免把长录音的全文再次塞进上下文。
const REFINE_TRANSCRIPT_CHARS: usize = 24_000;
/// 历史调整对话最多带多少字符（从最近一轮往前取，超出省略更早的）。
const REFINE_HISTORY_CHARS: usize = 8_000;

/// 对话调整纪要的提示词。
///
/// 与「重新生成」不同：以当前纪要为基础，只按用户这一轮的修改意见调整，
/// 其余部分尽量保持原样；转写原文与背景资料作为事实依据，防止越改越偏。
fn refine_prompt(
    instruction: &str,
    current_summary: &str,
    transcript: &str,
    reference: &str,
    history: &[crate::adjustments::Turn],
) -> String {
    let transcript = truncate_chars(transcript.trim(), REFINE_TRANSCRIPT_CHARS);
    let reference = reference_block(reference);
    let conversation = conversation_block(history);
    format!(
        "你是一名专业的中文会议纪要助理。用户已经有一份会议纪要，并提出了修改要求。\
请按用户要求修订这份纪要。\n\n\
要求：\n\
1. 只按用户的修改要求调整（例如压缩篇幅、纠正侧重点、增删内容），没有要求改动的部分尽量保持原样。\n\
2. 以转写原文与参考背景资料为准，不要编造原文没有提到的信息。\n\
3. 保持 Markdown 格式；用户明确要求换格式时按用户要求。\n\
4. 直接输出修订后的完整纪要正文，不要输出解释、前言或差异说明。\n\
5. 结合之前的调整对话理解上下文，但以「当前的会议纪要」为最新版本继续修订。{reference}{conversation}\n\n\
用户的修改要求：\n{instruction}\n\n\
当前的会议纪要：\n{current_summary}\n\n\
转写原文：\n{transcript}"
    )
}

/// 把之前的调整对话拼成上下文（只保留最近几轮，避免撑爆上下文）。
fn conversation_block(history: &[crate::adjustments::Turn]) -> String {
    if history.is_empty() {
        return String::new();
    }
    let mut picked: Vec<String> = Vec::new();
    let mut used = 0usize;
    for turn in history.iter().rev() {
        let instruction = truncate_chars(turn.instruction.trim(), 600);
        let summary = truncate_chars(turn.summary.trim(), 1600);
        let entry = format!("用户：{instruction}\n助手：{summary}");
        let len = entry.chars().count() + 2;
        if used + len > REFINE_HISTORY_CHARS && !picked.is_empty() {
            break;
        }
        used += len;
        picked.push(entry);
    }
    picked.reverse();
    let mut out = String::from("\n\n之前的调整对话（供参考，保持上下文一致；当前纪要已是最新结果）：\n");
    if picked.len() < history.len() {
        out.push_str("（更早的对话已省略）\n");
    }
    out.push_str(&picked.join("\n\n"));
    out
}

fn truncate_chars(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(limit).collect();
        out.push_str("\n…（内容过长，已截断）");
        out
    }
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
        let single = single_pass_prompt("只要三条要点。", "大家好，开始会议", "");
        assert!(single.starts_with("只要三条要点。"));
        assert!(single.contains("转写内容：\n大家好，开始会议"));
        assert!(!single.contains("参考背景资料"));

        // 长文案：提示词 + 各片段要点
        let reduce = reduce_prompt(
            "只要三条要点。",
            &["要点一".to_string(), "要点二".to_string()],
            "",
        );
        assert!(reduce.starts_with("只要三条要点。"));
        assert!(reduce.contains("【片段 1】\n要点一"));
        assert!(reduce.contains("【片段 2】\n要点二"));
    }

    #[test]
    fn reference_documents_are_carried_into_final_prompts() {
        let reference = "【文档：主题.md】\n本次会议主题：知更鸟 Robin 发布";
        let single = single_pass_prompt("只要三条要点。", "我们在做知更鸟", reference);
        assert!(single.contains("参考背景资料"));
        assert!(single.contains("本次会议主题：知更鸟 Robin 发布"));
        assert!(single.contains("转写内容：\n我们在做知更鸟"));
        let reduce = reduce_prompt("只要三条要点。", &["要点一".to_string()], reference);
        assert!(reduce.contains("本次会议主题：知更鸟 Robin 发布"));
    }

    #[test]
    fn refine_prompt_carries_instruction_current_summary_and_transcript() {
        let prompt = refine_prompt(
            "内容太多了，再总结一下",
            "## 会议结论\n旧纪要",
            "这是原始转写",
            "【文档：主题.md】\n会议主题",
            &[],
        );
        assert!(prompt.contains("用户的修改要求：\n内容太多了，再总结一下"));
        assert!(prompt.contains("当前的会议纪要：\n## 会议结论\n旧纪要"));
        assert!(prompt.contains("转写原文：\n这是原始转写"));
        assert!(prompt.contains("参考背景资料"));
        assert!(!prompt.contains("之前的调整对话（供参考"));
    }

    #[test]
    fn refine_prompt_carries_previous_adjustment_turns_as_context() {
        let history = vec![crate::adjustments::Turn {
            instruction: "先压缩一下".into(),
            summary: "## 第一版精简纪要".into(),
            created_at: "2026-11-03 10:00:00".into(),
        }];
        let prompt = refine_prompt("把待办加回来", "## 当前版", "转写", "", &history);
        assert!(prompt.contains("之前的调整对话"));
        assert!(prompt.contains("用户：先压缩一下"));
        assert!(prompt.contains("助手：## 第一版精简纪要"));
    }

    #[test]
    fn refine_prompt_truncates_overlong_transcript() {
        let long_transcript = "字".repeat(REFINE_TRANSCRIPT_CHARS + 100);
        let cut = truncate_chars(&long_transcript, 100);
        assert!(cut.contains("已截断"));
        assert!(cut.chars().count() < long_transcript.chars().count());
        let prompt = refine_prompt("简短一点", "旧纪要", &long_transcript, "", &[]);
        assert!(prompt.contains("已截断"));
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

    /// OpenAI 兼容端点的 `content` 是字符串。
    #[test]
    fn extracts_openai_string_content() {
        let body = json!({"choices": [{"message": {"content": "## 会议结论\n无"}}]});
        assert_eq!(
            extract_text(&Provider::OpenAiCompatible, &body).as_deref(),
            Some("## 会议结论\n无")
        );
    }

    /// Anthropic 的 `content` 是数组；以前只认 `content[0].text`，
    /// 多段时后面的内容会被丢掉。
    #[test]
    fn joins_anthropic_content_parts() {
        let body = json!({"content": [
            {"type": "text", "text": "第一段"},
            {"type": "text", "text": "第二段"}
        ]});
        assert_eq!(
            extract_text(&Provider::Anthropic, &body).as_deref(),
            Some("第一段第二段")
        );
    }

    /// 部分 OpenAI 兼容实现也返回数组形态，不能因此拿不到内容。
    #[test]
    fn joins_array_content_from_openai_compatible_endpoints() {
        let body = json!({"choices": [{"message": {"content": [
            {"type": "text", "text": "甲"}, {"type": "text", "text": "乙"}
        ]}}]});
        assert_eq!(
            extract_text(&Provider::OpenAiCompatible, &body).as_deref(),
            Some("甲乙")
        );
    }

    #[test]
    fn missing_or_empty_content_yields_none() {
        assert_eq!(extract_text(&Provider::OpenAiCompatible, &json!({})), None);
        assert_eq!(
            extract_text(
                &Provider::OpenAiCompatible,
                &json!({"choices": [{"message": {"content": ""}}]})
            )
            .as_deref(),
            Some("")
        );
        assert_eq!(
            extract_text(&Provider::Anthropic, &json!({"content": []})),
            None
        );
    }

    /// 合并提示词要把组里每段要点都带上，否则合并会丢内容。
    #[test]
    fn merge_prompt_keeps_every_item() {
        let group = vec!["要点甲".to_string(), "要点乙".to_string(), "要点丙".to_string()];
        let prompt = merge_prompt(&group);
        assert!(prompt.contains("【要点 1】\n要点甲"));
        assert!(prompt.contains("【要点 2】\n要点乙"));
        assert!(prompt.contains("【要点 3】\n要点丙"));
        // 要求保留事实/数字/名称，否则合并会退化成「几句话的空壳」
        assert!(prompt.contains("数字"));
    }

    /// 默认提示词必须能处理「不是会议」的音频 —— 只认会议格式的话，
    /// 课程 / 演讲会被模型整篇回成「无」，用户完全分不清是模型偷懒还是没内容。
    #[test]
    fn the_default_prompt_covers_non_meeting_audio() {
        // 两套格式都要有
        assert!(DEFAULT_SUMMARY_PROMPT.contains("## 会议结论"));
        assert!(DEFAULT_SUMMARY_PROMPT.contains("## 待办事项"));
        assert!(DEFAULT_SUMMARY_PROMPT.contains("## 待确认事项"));
        assert!(DEFAULT_SUMMARY_PROMPT.contains("## 主要内容"));
        assert!(DEFAULT_SUMMARY_PROMPT.contains("## 要点"));
        // 明确让模型先判断体裁
        assert!(DEFAULT_SUMMARY_PROMPT.contains("是不是一场会议"));
        // 并且禁止把本该有内容的一节写成「无」
        assert!(DEFAULT_SUMMARY_PROMPT.contains("不要把本该有内容的一节写成"));
    }

    /// 「200 但没正文」必须说清楚是哪一种，否则用户只能干瞪眼。
    #[test]
    fn empty_content_hint_points_at_the_real_cause() {
        let truncated = json!({"choices": [{"message": {"content": ""}, "finish_reason": "length"}]});
        // 「长度截断」要指向可调的参数，而不是让用户去换模型
        let hint = empty_content_hint(&truncated, "length", 1024);
        assert!(hint.contains("1024"), "提示里要带上当前上限：{hint}");
        assert!(hint.contains("单次输出上限"), "要指向设置项：{hint}");

        let reasoning = json!({"choices": [{"message": {"content": "", "reasoning_content": "想…"}}]});
        assert!(empty_content_hint(&reasoning, "stop", 8192).contains("推理"));

        let unexplained = json!({"choices": [{"message": {"content": ""}}]});
        assert!(empty_content_hint(&unexplained, "stop", 8192).contains("空内容"));
    }

    /// 桌面端只显示一句「哪类问题」，不要把整段响应体糊上去 ——
    /// 状态码与响应内容留在日志里。
    #[test]
    fn status_hints_say_what_to_fix() {
        assert!(status_hint(401, true).contains("API Key"));
        assert!(status_hint(403, true).contains("无权限"));
        assert!(status_hint(404, true).contains("接口地址"));
        assert!(status_hint(429, true).contains("额度"));
        assert!(status_hint(500, true).contains("服务端"));
        assert!(status_hint(503, true).contains("服务端"));
        // 没归类到的状态码也要能说清楚是 HTTP 几
        assert!(status_hint(418, true).contains("418"));
        // 提示里不该出现响应体之类的大段内容
        assert!(status_hint(400, true).chars().count() < 60);
    }

    /// **真踩过**：地址写错时请求打到了网关，对方回 403，
    /// 旧逻辑直接说「你的 Key 没有权限」—— 用户 Key 明明是对的，只是没打到模型服务。
    #[test]
    fn a_403_from_the_wrong_address_does_not_blame_the_api_key() {
        let wrong_address = status_hint(403, false);
        assert!(wrong_address.contains("接口地址"));
        assert!(!wrong_address.contains("API Key"));
        assert!(!wrong_address.contains("无权限"));

        // 真的是模型服务回 403，才说权限
        assert!(status_hint(403, true).contains("无权限"));

        // 5xx 同理：不像模型接口时多半是网关在报错
        assert!(status_hint(502, false).contains("接口地址"));
        assert!(status_hint(502, true).contains("服务端"));

        // 404：像模型接口 → 可能是模型名错；不像 → 多半是少写了 /v1
        assert!(status_hint(404, true).contains("模型名"));
        assert!(status_hint(404, false).contains("/v1"));

        // 实测：POST 到 example.com 这类普通网站会返回 405 + HTML
        assert!(status_hint(405, false).contains("接口地址"));
        // 没归类到的状态码，只要响应不像模型接口，也要指向地址
        assert!(status_hint(418, false).contains("接口地址"));
    }

    /// 认「像不像模型接口的错误体」，用来决定要不要把锅甩给 API Key。
    #[test]
    fn recognizes_provider_error_bodies() {
        // OpenAI 风格
        assert!(looks_like_api_error(
            r#"{"error":{"message":"Incorrect API key","type":"invalid_request_error"}}"#
        ));
        // Anthropic 风格
        assert!(looks_like_api_error(
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#
        ));
        // 部分兼容实现直接给字符串
        assert!(looks_like_api_error(r#"{"error":"invalid token"}"#));

        // 下面这些都不是模型接口给的
        assert!(!looks_like_api_error("<!DOCTYPE html><html>403 Forbidden</html>"));
        assert!(!looks_like_api_error("<html><body>blocked</body></html>"));
        assert!(!looks_like_api_error("Forbidden"));
        // Cloudflare / 网关的通用 JSON：只有 message，没有 error
        assert!(!looks_like_api_error(r#"{"message":"Forbidden"}"#));
        assert!(!looks_like_api_error(""));
    }

    /// 真实踩过：4705 字符的转写，模型回了 34 字符（三个小节全是「无」）。
    /// 这种要能认出来并重试一次；短转写本来就该有短纪要，不能误判。
    #[test]
    fn spots_a_summary_that_is_too_short_for_the_transcript() {
        // 三个小节全是「无」的典型空壳
        let shell = "## 会议结论\n无\n\n## 待办事项\n无\n\n## 待确认事项\n无";
        assert!(shell.chars().count() < SUSPICIOUS_SUMMARY_CHARS);
        assert!(looks_empty(shell, 4705));

        // 正常长度的纪要
        let real = "## 会议结论\n".to_string() + &"讨论了现代汉语的定义。".repeat(20);
        assert!(!looks_empty(&real, 4705));

        // 转写本身就很短：纪要短是正常的，不该触发重试
        assert!(!looks_empty(shell, 100));
    }

    /// 劈半是「某段失败也不丢内容」的兜底手段，不能丢字、不能把句子劈断。
    #[test]
    fn splitting_in_half_keeps_every_character() {
        let text = "第一行内容\n第二行内容\n第三行内容\n第四行内容";
        let (left, right) = split_in_half(text);
        assert!(!left.is_empty() && !right.is_empty());
        // 拼回去要和原文一致（只差被 trim 掉的空白）
        assert_eq!(format!("{left}\n{right}"), text);
        // 优先在换行处断开
        assert!(!left.ends_with("行内"), "不该把一行劈成两截：{left}");
        assert!(left.starts_with("第一行"));

        // 单行没换行也要能劈开
        let one_line = "字".repeat(1000);
        let (a, b) = split_in_half(&one_line);
        assert_eq!(a.chars().count(), 500);
        assert_eq!(b.chars().count(), 500);

        // 两边长度大体相当
        let (a, b) = split_in_half(&"汉".repeat(600));
        assert!(a.chars().count() >= 250 && b.chars().count() >= 250);
    }

    /// 劈半有最小粒度：否则「一直失败」会变成无限递归。
    #[test]
    fn the_split_floor_is_lower_than_a_chunk() {
        assert!(MIN_SPLIT_CHARS < CHUNK_SIZE);
        // 6000 → 3000 → 1500 → 750（低于 800 就停），最多 3 层
        assert!(CHUNK_SIZE / 2 / 2 / 2 < MIN_SPLIT_CHARS);
    }

    #[test]
    fn provider_labels_are_readable() {
        assert_eq!(provider_label(&Provider::OpenAiCompatible), "OpenAI 兼容");
        assert_eq!(provider_label(&Provider::Anthropic), "Anthropic");
    }
}
