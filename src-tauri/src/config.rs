//! 应用配置：单个 JSON 文件，字段少而精。
//!
//! 资源路径（models / funasr exe）与配置路径在启动时由 Tauri 注入；
//! 未注入时回退到可执行文件所在目录，便于单元测试与 CLI 运行。

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::{fs, path::PathBuf};

/// 随包分发的资源目录（models / funasr exe 所在处），启动时注入。
static RESOURCE_DIR: OnceLock<PathBuf> = OnceLock::new();
/// 配置文件完整路径，启动时注入。
static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();
/// 默认会议存储目录，启动时注入。
static DEFAULT_STORAGE_DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn set_resource_dir(dir: PathBuf) {
    let _ = RESOURCE_DIR.set(dir);
}

pub fn set_config_path(path: PathBuf) {
    let _ = CONFIG_PATH.set(path);
}

pub fn set_default_storage_dir(dir: PathBuf) {
    let _ = DEFAULT_STORAGE_DIR.set(dir);
}

pub fn resource_dir() -> PathBuf {
    RESOURCE_DIR.get().cloned().unwrap_or_else(exe_dir)
}

/// 可执行文件所在目录，也就是**安装目录**（未注入资源目录时的回退）。
///
/// 默认会议目录挂在它下面（见 `Default::default`），所以它必须是 ASCII ——
/// 安装包把程序装到 `...\Robin\`，装出来的路径才不会带中文。
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(PathBuf::from))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Provider {
    OpenAiCompatible,
    Anthropic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub storage_dir: PathBuf,
    /// VAD 可执行文件（`llama-funasr-vad.exe`），只用来出切分边界。
    #[serde(default)]
    pub asr_vad_exe: PathBuf,
    /// SenseVoice int8 的 ONNX 权重。
    /// 说话人分离：分割模型（pyannote）。
    #[serde(default)]
    pub diarize_segmentation: PathBuf,
    /// 说话人分离：声纹模型（3D-Speaker）。
    #[serde(default)]
    pub diarize_embedding: PathBuf,
    /// 上次是否勾选「区分说话人」——只用来预填弹窗，不决定行为。
    #[serde(default = "default_diarize")]
    pub diarize: bool,
    /// 上次填的人数，预填弹窗用。
    #[serde(default = "default_diarize_speakers")]
    pub diarize_speakers: u32,
    /// 转写线程数（`0` = 自动，按核数 - 2）。默认 4：SenseVoice 对线程数不敏感，
    /// 4 线程只比 16 线程慢 5%~10%，但 CPU 占用少一个数量级。
    #[serde(default = "default_asr_threads")]
    pub asr_threads: u32,
    pub asr_model: PathBuf,
    /// SenseVoice 词表。
    #[serde(default)]
    pub asr_tokens: PathBuf,
    pub asr_vad: PathBuf,
    pub provider: Provider,
    pub api_base_url: String,
    pub api_key: String,
    pub model_name: String,
    /// 生成会议纪要用的提示词，用户可在设置里改。
    ///
    /// 转写正文由程序追加在它之后，所以里面不要写占位符。
    /// 清空则退回内置默认（见 `summary::DEFAULT_SUMMARY_PROMPT`）。
    #[serde(default = "default_summary_prompt")]
    pub summary_prompt: String,
    /// 转写完成后自动生成会议纪要。默认**关闭**：需要先配好大模型端点，
    /// 新用户没配就直接报错会很难理解，所以让他们自己打开。
    #[serde(default)]
    pub generate_summary: bool,
    /// 录音用的麦克风设备名；`None` 表示系统默认设备。
    #[serde(default)]
    pub mic_device: Option<String>,
    /// 录制系统声音时使用的扬声器设备名；`None` 表示系统默认设备。
    #[serde(default)]
    pub system_device: Option<String>,
    /// 是否同时录制系统声音。默认**打开**（开会时电脑里通常也在出声），可手动关掉。
    #[serde(default = "default_capture_system")]
    pub capture_system: bool,
    /// 摘要分块提取时的并发请求数（默认 3）。
    #[serde(default = "default_summary_concurrency")]
    pub summary_concurrency: usize,
    /// 相邻摘要请求之间的最小间隔（毫秒），用于遵守接口 RPM 限制（默认 300）。
    #[serde(default = "default_summary_interval_ms")]
    pub summary_interval_ms: u64,
    /// 单次请求的**输出**上限（token）。
    ///
    /// 这个值以前是写死的：分段提取 1024、最终成文 8192。1024 对「会先输出推理过程」
    /// 的模型来说根本不够 —— token 全被推理吃掉，正文为空、`finish_reason` 是 `length`，
    /// 用户看到的就是「第 6/10 段关键信息提取失败：模型输出被长度上限截断」。
    /// 现在做成参数，模型偏保守时用户自己调大即可。
    #[serde(default = "default_summary_max_tokens")]
    pub summary_max_tokens: u32,
    /// 运行日志保留天数（默认 7）。日志落在安装目录下的 `logs/`。
    #[serde(default = "default_log_retention_days")]
    pub log_retention_days: u64,
}

pub fn default_summary_concurrency() -> usize {
    3
}

pub fn default_summary_interval_ms() -> u64 {
    300
}

/// 默认输出上限。8192 足够容纳「推理过程 + 一段像样的纪要」，
/// 又不至于超出大多数模型的 max output 限制。
pub fn default_summary_max_tokens() -> u32 {
    8192
}

/// 默认转写线程数。
///
/// 实测（22.7 分钟会议，20 逻辑核）：4 线程 48.8s / 16 线程 45.4s —— 只差 7%，
/// 但 CPU 从 14 核降到 4 核。SenseVoice 是小模型、分段又短，线程加多了基本是白烧。
fn default_asr_threads() -> u32 {
    4
}

/// 默认勾选「区分说话人」：分离已经降到 22 分钟多等 17 秒，
/// 而说话人标签是纪要里最常被追问的信息。
fn default_diarize() -> bool {
    true
}

/// 弹窗里默认的人数。实测 3 人的会议最常见，用户可改成任意数字。
fn default_diarize_speakers() -> u32 {
    3
}

pub fn default_log_retention_days() -> u64 {
    7
}

pub fn default_capture_system() -> bool {
    true
}

/// 会议纪要提示词的默认值。放在 `summary` 模块里（那是它的语义归属），
/// 这里只是把它接成 serde 的默认值。模块间互相引用在同 crate 内是允许的。
pub fn default_summary_prompt() -> String {
    crate::summary::DEFAULT_SUMMARY_PROMPT.to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        let root = resource_dir();
        Self {
            // 默认会议目录 = 安装目录下的 `Meetings`（不是 `%APPDATA%`）：
            // 用户能直接看到录音落在哪，路径也保持全 ASCII。
            // 安装目录不可写（例如装到 Program Files）时由 `lib.rs` 启动逻辑换成应用数据目录。
            storage_dir: DEFAULT_STORAGE_DIR
                .get()
                .cloned()
                .unwrap_or_else(|| exe_dir().join("Meetings")),
            asr_vad_exe: root.join("llama-funasr-vad.exe"),
            diarize_segmentation: root.join("models/diarization-segmentation.int8.onnx"),
            diarize_embedding: root.join("models/diarization-embedding.onnx"),
            diarize: default_diarize(),
            diarize_speakers: default_diarize_speakers(),
            asr_threads: default_asr_threads(),
            asr_model: root.join("models/sensevoice-int8.onnx"),
            asr_tokens: root.join("models/sensevoice-tokens.txt"),
            asr_vad: root.join("models/fsmn-vad.gguf"),
            provider: Provider::OpenAiCompatible,
            api_base_url: "https://api.openai.com/v1".into(),
            api_key: String::new(),
            model_name: "gpt-4o-mini".into(),
            summary_prompt: default_summary_prompt(),
            generate_summary: false,
            mic_device: None,
            system_device: None,
            capture_system: default_capture_system(),
            summary_concurrency: default_summary_concurrency(),
            summary_interval_ms: default_summary_interval_ms(),
            summary_max_tokens: default_summary_max_tokens(),
            log_retention_days: default_log_retention_days(),
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    CONFIG_PATH.get().cloned()
}

pub fn load() -> Result<AppConfig> {
    let Some(path) = config_path() else {
        return Ok(AppConfig::default());
    };
    if !path.exists() {
        return Ok(AppConfig::default());
    }
    let mut config: AppConfig = serde_json::from_str(&fs::read_to_string(path)?)?;
    let defaults = AppConfig::default();
    // 四个 ASR 路径**无条件**重置为安装目录推算出来的值。
    //
    // 它们不是用户配置项，而是安装目录的派生物，所以旧配置文件里存的值一律不可信：
    // 老版本存的是 `sensevoice-small-q8.gguf`（GGUF），新引擎要的是
    // `sensevoice-int8.onnx`。旧文件如果恰好还在（升级安装、绿色版并存），
    // 「文件存在就保留」这种修法会把它留下来，然后 sherpa 拿 GGUF 当 ONNX 加载，
    // onnxruntime 直接 abort —— 表现为转写刚开跑就闪退（0xC0000409 / ucrtbase.dll）。
    config.asr_vad_exe = defaults.asr_vad_exe;
    config.asr_model = defaults.asr_model;
    config.asr_tokens = defaults.asr_tokens;
    config.asr_vad = defaults.asr_vad;
    config.diarize_segmentation = defaults.diarize_segmentation;
    config.diarize_embedding = defaults.diarize_embedding;
    Ok(config)
}

pub fn save(config: &AppConfig) -> Result<()> {
    let Some(path) = config_path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_string_pretty(config)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_storage_dir_lives_under_the_install_dir() {
        // 没人注入默认目录时，回退到「可执行文件所在目录 / Meetings」。
        // 安装包把程序装进 `...\Robin\`，所以这条路径天然是 ASCII，
        // 传给 FunASR 子进程时不会因为中文被转成乱码。
        let config = AppConfig::default();
        assert_eq!(
            config.storage_dir.file_name().and_then(|name| name.to_str()),
            Some("Meetings")
        );
        assert_eq!(config.storage_dir.parent(), Some(exe_dir().as_path()));
    }

    #[test]
    fn new_settings_have_sensible_defaults() {
        let config = AppConfig::default();
        assert_eq!(config.summary_concurrency, 3);
        assert_eq!(config.summary_interval_ms, 300);
        // 默认 4 线程：只比满线程慢 7%，CPU 占用少一个数量级
        assert_eq!(config.asr_threads, 4);
        assert_eq!(config.log_retention_days, 7);
        assert_eq!(config.mic_device, None);
        assert_eq!(config.system_device, None);
        // 默认同时录电脑声音（开会时电脑里通常也在出声）。
        assert!(config.capture_system);
        // 默认不自动生成纪要：还没配大模型端点，直接跑会报错。
        assert!(!config.generate_summary);
        // 提示词默认就是内置那份，用户能直接看到并改。
        assert_eq!(config.summary_prompt, crate::summary::DEFAULT_SUMMARY_PROMPT);
    }

    #[test]
    fn config_roundtrips_through_json() {
        let config = AppConfig::default();
        let json = serde_json::to_string(&config).unwrap();
        let parsed: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.summary_concurrency, config.summary_concurrency);
        assert_eq!(parsed.summary_interval_ms, config.summary_interval_ms);
        assert_eq!(parsed.asr_threads, config.asr_threads);
        assert_eq!(parsed.asr_vad_exe, config.asr_vad_exe);
        assert_eq!(parsed.asr_tokens, config.asr_tokens);
    }

    #[test]
    fn recording_devices_roundtrip_through_json() {
        let mut config = AppConfig::default();
        config.mic_device = Some("麦克风 (USB)".into());
        config.system_device = Some("扬声器 (Realtek)".into());
        config.capture_system = true;

        let json = serde_json::to_string(&config).unwrap();
        let parsed: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.mic_device.as_deref(), Some("麦克风 (USB)"));
        assert_eq!(parsed.system_device.as_deref(), Some("扬声器 (Realtek)"));
        assert!(parsed.capture_system);
    }

    #[test]
    fn legacy_config_without_new_fields_uses_defaults() {
        let legacy = r#"{
            "storage_dir":"C:\\x","asr_executable":"C:\\a","asr_model":"C:\\m",
            "asr_vad":"C:\\v","provider":"OpenAiCompatible","api_base_url":"http://x",
            "api_key":"k","model_name":"m"}"#;
        let parsed: AppConfig = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.summary_concurrency, 3);
        assert_eq!(parsed.summary_interval_ms, 300);
        assert_eq!(parsed.log_retention_days, 7);
        assert_eq!(parsed.mic_device, None);
        assert_eq!(parsed.system_device, None);
        assert!(parsed.capture_system);
        assert!(!parsed.generate_summary);
        // 老配置里没有这个字段，必须补上内置默认，而不是留空 ——
        // 留空会让用户看到空输入框，也容易被当成"没有提示词"。
        assert_eq!(parsed.summary_prompt, crate::summary::DEFAULT_SUMMARY_PROMPT);
    }

    #[test]
    fn a_custom_summary_prompt_survives_a_roundtrip() {
        let mut config = AppConfig::default();
        config.summary_prompt = "用日语输出，只要三条要点。".into();

        let json = serde_json::to_string(&config).unwrap();
        let parsed: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.summary_prompt, "用日语输出，只要三条要点。");
    }
}
