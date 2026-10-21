//! 语音识别：`fsmn-vad` 切段 → sherpa-onnx 进程内解码 SenseVoice。
//!
//! 为什么是两段式而不是一条命令完事：
//!
//! - **切分粒度直接决定质量**。SenseVoice 是短段模型，同一段录音用 190 个细段
//!   切分比用 90 个粗段多认 7%~10% 的字（实测 2267 vs 2060 汉字），
//!   所以切分交给 `llama-funasr-vad.exe`，不用 sherpa 自带的 silero VAD。
//! - **解码必须进程内**。sherpa 的 CLI 每处理一个文件都有约 0.7 秒固定开销，
//!   190 个切片就是 148 秒；进程内一次性加载模型后逐段解码只要 18.5 秒。
//!
//! 语言固定为 `zh`：SenseVoice 是多语种模型，不指定语言时每个 VAD 段自己猜，
//! 噪声段会猜成英文/日文/粤语，产出 `Yeah.` / `年が始場がいい。` 这类垃圾。
//! 实测同一段录音 `auto` 出 8 段英文幻觉、`zh` 出 0 段，且汉字多 7.6%。
//! 指定语言不会把英文译成中文——纯英文音频在 zh 下的输出与 en 完全一致。

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

use sherpa_onnx::{
    OfflineQwen3ASRModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineSenseVoiceModelConfig,
};

use crate::logging;

/// 一个转写分段（对应界面上的一条字幕）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Segment {
    /// 从 1 开始的序号。
    pub index: String,
    /// 时间区间，如 `00:00:01.380 --> 00:00:07.230`。
    pub range: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transcript {
    pub text: String,
    pub markdown: String,
    /// 结构化分段，供界面直接渲染。
    pub segments: Vec<Segment>,
    /// 最后一段的结束时间（秒），用于估算音频时长；无段落时为 None。
    pub duration_secs: Option<f64>,
}

/// 识别引擎。默认 SenseVoice（随包，52 秒转完 22 分钟会议）；
/// Qwen3 需要用户显式下载模型，速度慢约 18 倍，但产品名与标点更准。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    SenseVoice,
    Qwen3,
}

impl Engine {
    pub fn label(&self) -> &'static str {
        match self {
            Engine::SenseVoice => "SenseVoice",
            Engine::Qwen3 => "Qwen3-ASR",
        }
    }

    /// 配置里存的值；不认识的一律当默认引擎。
    pub fn from_slug(slug: &str) -> Engine {
        match slug {
            "qwen3" => Engine::Qwen3,
            _ => Engine::SenseVoice,
        }
    }
}

/// 实际跑推理的设备。
///
/// **只有 CPU 一种。** 显卡这条路已经在真实硬件上试完了：GTX 1060 + 官方 sherpa-onnx
/// CUDA 包（sm_61 能跑、显存也够），同一段 180 秒音频 SenseVoice 9.3 s → 17.6 s、
/// Qwen3 61~86 s → 147.9 s，两个都更慢。原因是 int8 权重 + batch=1 + VAD 切成 30 秒
/// 小段逐段解码，每段一次的显存搬运与 kernel 启动盖过了计算。
/// 数据与推演见 `docs/开发与打包.md`「不做 GPU 加速」。别再往这个枚举里加变体。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Backend {
    Cpu,
}

impl Backend {
    pub fn label(&self) -> &'static str {
        match self {
            Backend::Cpu => "CPU",
        }
    }

    /// 写进清单与界面的标识。
    pub fn slug(&self) -> &'static str {
        match self {
            Backend::Cpu => "cpu",
        }
    }

    /// 从 slug 还原；不认识就返回 None（清单是外部文件，不轻信）。
    /// 老清单里可能还留着 `cuda` / `vulkan`（当年多引擎时代写的），一律当没写。
    pub fn from_slug(slug: &str) -> Option<Backend> {
        match slug {
            "cpu" => Some(Backend::Cpu),
            _ => None,
        }
    }

    /// onnxruntime 的 execution provider 名。
    fn provider(&self) -> &'static str {
        match self {
            Backend::Cpu => "cpu",
        }
    }
}

/// 一次转写的运行信息：实际设备与耗时。
#[derive(Debug, Clone, Serialize)]
pub struct RunInfo {
    pub backend: Backend,
    /// 设备名，如 `NVIDIA GeForce RTX 4060`；CPU 后端没有设备名。
    pub device: Option<String>,
    /// 本次转写耗时（秒）。
    pub secs: f64,
}

impl RunInfo {
    pub fn label(&self) -> String {
        match &self.device {
            Some(device) => format!("{} · {device}", self.backend.label()),
            None => self.backend.label().to_string(),
        }
    }
}

/// 转写引擎。四个路径都由配置提供，缺一个就在开跑前报出来，
/// 而不是等模型加载到一半才失败。
pub struct AsrRunner {
    /// `llama-funasr-vad.exe`，只用来出切分边界。
    pub vad_exe: PathBuf,
    /// `fsmn-vad.gguf`。
    pub vad: PathBuf,
    /// `model.int8.onnx`（SenseVoice int8，239 MB）。
    pub model: PathBuf,
    /// `tokens.txt`。
    pub tokens: PathBuf,
    /// 用哪个引擎识别。
    pub engine: Engine,
    /// Qwen3 模型目录（`models/qwen3/`）；只有 engine 为 Qwen3 时才用到。
    pub qwen3_dir: PathBuf,
}

impl AsrRunner {
    /// 转写音频，返回转写结果与这次实际的运行信息。
    pub fn transcribe(&self, audio: &Path) -> Result<(Transcript, RunInfo)> {
        self.check_paths()?;
        let started = Instant::now();

        let bounds = self.vad_segments(audio)?;
        if bounds.is_empty() {
            bail!("VAD 没有切出任何语音段，这段音频可能是纯静音");
        }
        logging::info(format!("VAD 切出 {} 段，开始识别", bounds.len()));

        let (rate, samples) = read_wav(audio)?;
        let recognizer = self.build_recognizer()?;

        let mut pieces: Vec<(f64, f64, String)> = Vec::with_capacity(bounds.len());
        for (start, end) in &bounds {
            // 用户按了「停止」就立刻收工。进程内解码没有子进程可杀，
            // 所以取消粒度是一段（约 0.1 秒），比原来杀进程还快。
            if crate::cancel::is_cancelled() {
                bail!(crate::cancel::CANCELLED_MESSAGE);
            }
            let from = (*start * rate as f64) as usize;
            let to = ((*end * rate as f64) as usize).min(samples.len());
            if to <= from {
                continue;
            }
            let stream = recognizer.create_stream();
            stream.accept_waveform(rate, &samples[from..to]);
            recognizer.decode(&stream);
            let text = stream
                .get_result()
                .map(|result| result.text.trim().to_string())
                .unwrap_or_default();
            // 纯静音段会解出空串，或者把特殊 token 当文字吐出来（`<sil>`），
            // 两种都不该进字幕。
            if text.is_empty() || text.starts_with('<') {
                continue;
            }
            pieces.push((*start, *end, text));
        }

        if pieces.is_empty() {
            bail!("识别结果为空，没有可用于生成纪要的内容");
        }

        let transcript = build_transcript(&pieces);
        let secs = started.elapsed().as_secs_f64();
        logging::info(format!(
            "转写完成：{} 段，{} 字，耗时 {secs:.1}s",
            transcript.segments.len(),
            transcript.text.chars().count()
        ));
        Ok((
            transcript,
            RunInfo {
                backend: Backend::Cpu,
                device: None,
                secs,
            },
        ))
    }

    fn check_paths(&self) -> Result<()> {
        for (label, path) in [("VAD 可执行文件", &self.vad_exe), ("VAD 模型", &self.vad)] {
            if !path.is_file() {
                bail!("{label}不存在：{}", path.display());
            }
        }
        match self.engine {
            Engine::SenseVoice => {
                for (label, path) in [("ASR 模型", &self.model), ("词表", &self.tokens)] {
                    if !path.is_file() {
                        bail!("{label}不存在：{}", path.display());
                    }
                }
                // 只认 ONNX。旧版本留下的是 `.gguf`（llama.cpp 用的），
                // 把 GGUF 喂给 onnxruntime 不是报错而是**整进程 abort**，
                // 所以这里用扩展名提前拦住，给一句人话而不是闪退。
                if self.model.extension().and_then(|e| e.to_str()) != Some("onnx") {
                    bail!(
                        "ASR 模型格式不对：{} —— 需要 .onnx（SenseVoice int8），请重新安装",
                        self.model.display()
                    );
                }
            }
            Engine::Qwen3 => {
                if !self.qwen3_dir.is_dir() {
                    bail!(
                        "Qwen3 模型还没下载：{}（在设置里选择「准确」模式会自动下载）",
                        self.qwen3_dir.display()
                    );
                }
            }
        }
        Ok(())
    }

    /// 用 fsmn-vad 出语音段边界（秒）。
    fn vad_segments(&self, audio: &Path) -> Result<Vec<(f64, f64)>> {
        let mut command = Command::new(&self.vad_exe);
        command.args([
            "-m",
            self.vad.to_str().context("VAD 模型路径无效")?,
            "-a",
            audio.to_str().context("录音路径无效")?,
        ]);
        hide_console_window(&mut command);
        logging::info(format!(
            "调用 VAD：{} -m {} -a {}",
            self.vad_exe.display(),
            self.vad.display(),
            audio.display()
        ));
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("启动 VAD 失败")?;
        crate::cancel::register_child(child.id());
        let output = child.wait_with_output();
        crate::cancel::clear_child();
        let output = output.context("等待 VAD 进程失败")?;

        if crate::cancel::is_cancelled() {
            bail!(crate::cancel::CANCELLED_MESSAGE);
        }
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            bail!("VAD 失败：{}", stderr.trim());
        }
        Ok(parse_vad(&String::from_utf8_lossy(&output.stdout)))
    }

    fn build_recognizer(&self) -> Result<OfflineRecognizer> {
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.num_threads = threads();
        config.model_config.provider = Some(Backend::Cpu.provider().into());

        match self.engine {
            Engine::SenseVoice => {
                config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                    model: Some(self.model.to_string_lossy().into_owned()),
                    language: Some("zh".into()),
                    use_itn: true,
                };
                config.model_config.tokens = Some(self.tokens.to_string_lossy().into_owned());
            }
            Engine::Qwen3 => {
                config.model_config.qwen3_asr = OfflineQwen3ASRModelConfig {
                    conv_frontend: Some(join(&self.qwen3_dir, "conv_frontend.onnx")),
                    encoder: Some(join(&self.qwen3_dir, "encoder.int8.onnx")),
                    decoder: Some(join(&self.qwen3_dir, "decoder.int8.onnx")),
                    tokenizer: Some(join(&self.qwen3_dir, "tokenizer")),
                    ..Default::default()
                };
            }
        }

        let started = Instant::now();
        let recognizer = OfflineRecognizer::create(&config)
            .with_context(|| format!("加载 {} 模型失败", self.engine.label()))?;
        logging::info(format!(
            "{} 加载完成，耗时 {:.2}s（{} 线程）",
            self.engine.label(),
            started.elapsed().as_secs_f32(),
            config.model_config.num_threads
        ));
        Ok(recognizer)
    }
}

/// 子路径转成 sherpa 要的 `String`。日志与错误里都用斜杠统一。
fn join(dir: &Path, name: &str) -> String {
    dir.join(name).to_string_lossy().replace('\\', "/")
}

/// 解码线程数。留出两个核给界面与音频采集，避免转写把机器压死。
fn threads() -> i32 {
    let total = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    total.saturating_sub(2).clamp(1, 16) as i32
}

/// 解析 fsmn-vad 的输出：每行 `起始毫秒 结束毫秒`，其余行（如 `[vad] 190 segments`）忽略。
fn parse_vad(stdout: &str) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        let (Some(start), Some(end), None) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(start), Ok(end)) = (start.parse::<u64>(), end.parse::<u64>()) else {
            continue;
        };
        if end > start {
            out.push((start as f64 / 1000.0, end as f64 / 1000.0));
        }
    }
    out
}

/// 读 wav 成单声道 f32（-1.0 ~ 1.0）。
///
/// 采样率原样返回：sherpa 的 `accept_waveform` 会按传入的采样率自己重采样，
/// 所以 48 kHz 的录音不需要在这里先转 16 kHz。
fn read_wav(path: &Path) -> Result<(i32, Vec<f32>)> {
    let mut reader = hound::WavReader::open(path)
        .with_context(|| format!("读取音频失败：{}", path.display()))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;

    let mono: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => {
            let all: Vec<f32> = reader
                .samples::<f32>()
                .collect::<std::result::Result<_, _>>()
                .context("解码音频采样失败")?;
            all.chunks(channels)
                .map(|frame| frame.iter().sum::<f32>() / channels as f32)
                .collect()
        }
        hound::SampleFormat::Int => {
            let bits = spec.bits_per_sample.max(1);
            let scale = (1i64 << (bits - 1)) as f32;
            let all: Vec<i32> = reader
                .samples::<i32>()
                .collect::<std::result::Result<_, _>>()
                .context("解码音频采样失败")?;
            all.chunks(channels)
                .map(|frame| frame.iter().sum::<i32>() as f32 / channels as f32 / scale)
                .collect()
        }
    };
    Ok((spec.sample_rate as i32, mono))
}

/// 把「起止秒 + 文本」拼成界面要的分段与 markdown。
fn build_transcript(pieces: &[(f64, f64, String)]) -> Transcript {
    let mut markdown = String::new();
    let mut segments = Vec::with_capacity(pieces.len());
    for (offset, (start, end, text)) in pieces.iter().enumerate() {
        let index = (offset + 1).to_string();
        let range = format!("{} --> {}", stamp(*start), stamp(*end));
        markdown.push_str(&format!("**{index} · {range}**\n{text}\n\n"));
        segments.push(Segment {
            index,
            range,
            text: text.clone(),
        });
    }
    Transcript {
        text: pieces
            .iter()
            .map(|(_, _, text)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        markdown,
        segments,
        duration_secs: pieces.last().map(|(_, end, _)| *end),
    }
}

/// 秒 → `HH:MM:SS.mmm`。
fn stamp(seconds: f64) -> String {
    let total = seconds.max(0.0);
    let hours = (total / 3600.0) as u64;
    let minutes = ((total % 3600.0) / 60.0) as u64;
    let secs = total % 60.0;
    format!("{hours:02}:{minutes:02}:{secs:06.3}")
}

/// 把 `build_transcript` 生成的 markdown 还原成分段。
///
/// 详情页要从磁盘上的 `transcript.md` 读回结构化分段；格式与生成端一一对应，
/// 配了 round-trip 单测保证两边不会走偏。
pub fn parse_markdown(markdown: &str) -> Vec<Segment> {
    let normalized = markdown.replace("\r\n", "\n");
    let mut segments = Vec::new();
    for block in normalized.split("\n\n") {
        let block = block.trim_matches('\n');
        if block.is_empty() {
            continue;
        }
        let mut lines = block.lines();
        let Some(header) = lines.next() else { continue };
        let Some(inner) = header
            .trim()
            .strip_prefix("**")
            .and_then(|rest| rest.strip_suffix("**"))
        else {
            continue;
        };
        let Some((index, range)) = inner.split_once(" · ") else {
            continue;
        };
        let text = lines.collect::<Vec<_>>().join("\n").trim().to_string();
        if text.is_empty() {
            continue;
        }
        segments.push(Segment {
            index: index.trim().to_string(),
            range: range.trim().to_string(),
            text,
        });
    }
    segments
}

/// 隐藏 Windows 上弹出的控制台窗口。
#[cfg(target_os = "windows")]
fn hide_console_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// 非 Windows 平台空实现，保证跨平台可编译。
#[cfg(not(target_os = "windows"))]
fn hide_console_window(_command: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// VAD 输出里混着日志行，只认「两个纯数字」的行。
    #[test]
    fn parses_vad_output_and_skips_log_lines() {
        let stdout = "[vad] 190 segments (max_seg=30000ms)\n1380 7230\n9000 21560\n\n";
        assert_eq!(parse_vad(stdout), vec![(1.38, 7.23), (9.0, 21.56)]);
    }

    /// 结束时间不大于起始时间的段是脏数据，直接丢掉。
    #[test]
    fn drops_vad_segments_that_do_not_advance() {
        assert!(parse_vad("1000 1000\n2000 1500\n").is_empty());
    }

    /// 时间戳固定成三位毫秒，界面按字符串排序才不会乱。
    #[test]
    fn stamps_seconds_with_three_decimals() {
        assert_eq!(stamp(1.38), "00:00:01.380");
        assert_eq!(stamp(3725.5), "01:02:05.500");
    }

    /// 分段序号从 1 开始，markdown 与 segments 必须一一对应。
    #[test]
    fn builds_markdown_and_segments_from_pieces() {
        let pieces = vec![
            (1.38, 7.23, "第一段".to_string()),
            (9.0, 21.56, "第二段".to_string()),
        ];
        let transcript = build_transcript(&pieces);
        assert_eq!(transcript.segments.len(), 2);
        assert_eq!(transcript.segments[0].range, "00:00:01.380 --> 00:00:07.230");
        assert_eq!(transcript.text, "第一段\n第二段");
        assert_eq!(transcript.duration_secs, Some(21.56));
        assert_eq!(parse_markdown(&transcript.markdown), transcript.segments);
    }

    /// 空结果集不该 panic，时长留 None。
    #[test]
    fn empty_pieces_produce_empty_transcript() {
        let transcript = build_transcript(&[]);
        assert!(transcript.segments.is_empty());
        assert_eq!(transcript.duration_secs, None);
        assert!(transcript.markdown.is_empty());
    }

    /// 后端 slug 要能双向转换，未知值返回 None。
    /// 老清单里的 `cuda` / `vulkan` 属于「不认识」，不能被当成可用后端。
    #[test]
    fn backend_slugs_roundtrip() {
        assert_eq!(Backend::from_slug("cpu"), Some(Backend::Cpu));
        assert_eq!(Backend::Cpu.slug(), "cpu");
        assert_eq!(Backend::from_slug("cuda"), None);
        assert_eq!(Backend::from_slug("vulkan"), None);
    }
}
