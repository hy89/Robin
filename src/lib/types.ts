/** 与 Rust 侧 `config::AppConfig` 对齐。 */
export type Provider = "OpenAiCompatible" | "Anthropic";

export interface AppConfig {
  storage_dir: string;
  asr_vad_exe: string;
  asr_tokens: string;
  /** 转写线程数；`0` = 自动（用满本机可用核数）。 */
  asr_threads: number;
  /** 上次是否勾选「区分说话人」，只用来预填弹窗。 */
  diarize: boolean;
  /** 上次填的人数，预填弹窗用。 */
  diarize_speakers: number;
  asr_model: string;
  asr_vad: string;
  provider: Provider;
  api_base_url: string;
  api_key: string;
  model_name: string;
  /** 生成会议纪要用的提示词；转写正文由后端追加在它之后，不要写占位符。 */
  summary_prompt: string;
  generate_summary: boolean;
  /** 录音用的麦克风设备名；null 表示系统默认设备。 */
  mic_device: string | null;
  /** 录制系统声音时使用的扬声器设备名；null 表示系统默认设备。 */
  system_device: string | null;
  /** 是否默认同时录制系统声音。 */
  capture_system: boolean;
  summary_concurrency: number;
  summary_interval_ms: number;
  /** 单次请求的输出上限（token）。会「先想后说」的模型要留足空间，否则正文可能为空。 */
  summary_max_tokens: number;
  /** 运行日志保留天数（默认 7）。日志落在安装目录下的 `logs/`。 */
  log_retention_days: number;
}

/** 与 Rust 侧 `lib::AppPaths` 对齐（设置页「数据与日志」）。 */
export interface AppPaths {
  /** 安装目录（程序本体与 `logs/` 所在处）。 */
  install_dir: string;
  /** 会议目录（可在设置里改）。 */
  storage_dir: string;
  /** 运行日志目录。 */
  log_dir: string;
  /** 配置文件所在目录。 */
  config_dir: string;
}

/** 与 Rust 侧 `AsrInfo` 对齐。 */
/** 后台任务快照（后端 `job_state` 的返回）。 */
export interface JobSnapshot {
  /** 后端任务 id；`cancel_job(id)` 用它取消指定任务。 */
  id: number;
  kind: "transcribe" | "summary";
  directory: string;
  title: string;
  /** Unix 秒。 */
  started_at: number;
  /** 详情页手动发起为 true，录音 / 导入流水线为 false。 */
  manual: boolean;
}

/** 一轮「对话调整纪要」的记录（存在会议目录的 `adjustments.json`）。 */
export interface AdjustmentEntry {
  /** 用户提出的调整要求。 */
  instruction: string;
  /** 这一轮调整后生成的纪要正文。 */
  summary: string;
  /** 调整时间。 */
  created_at: string;
}

/** 一个历史纪要版本（文件在会议目录的 `summaries/` 下）。 */
export interface SummaryVersion {
  /** 文件名，例如 `2026-10-22 10-31-05.md`。 */
  file: string;
  /** 显示用的归档时间。 */
  created_at: string;
  /** 正文字符数。 */
  chars: number;
}

export interface AsrInfo {
  executable: string;
  executable_exists: boolean;
  model: string;
  model_exists: boolean;
}

/** 与 Rust 侧 `asr::Segment` 对齐。 */
export interface TranscriptSegment {
  /** SRT 原始序号。 */
  index: string;
  /** 时间区间，如 `00:00:01.000 --> 00:00:03.000`。 */
  range: string;
  text: string;
  /** 说话人序号（从 1 开始）；没做分离或未覆盖时为空。 */
  speaker?: number | null;
}

/** 与 Rust 侧 `asr::Transcript` 对齐。 */
export interface Transcript {
  text: string;
  markdown: string;
  /** 结构化分段，界面直接渲染，不用再解 markdown。 */
  segments: TranscriptSegment[];
  /** 最后一段的结束时间（秒）；无段落时为 null。 */
  duration_secs: number | null;
}

/** 与 Rust 侧 `recorder::RecorderState` 对齐。 */
export type RecorderState = "idle" | "recording" | "paused";

/** 与 Rust 侧 `recorder::RecordingSnapshot` 对齐。 */
export interface RecordingSnapshot {
  state: RecorderState;
  /** 0.0 ~ 1.0（= mic_rms，保留旧字段名） */
  rms: number;
  /** 0.0 ~ 1.0（= mic_peak） */
  peak: number;
  mic_rms: number;
  mic_peak: number;
  system_rms: number;
  system_peak: number;
  capturing_system: boolean;
  duration_secs: number;
  /** 系统声音已落盘时长（秒），用于发现 loopback 落后。 */
  system_duration_secs: number;
}

/** 与 Rust 侧 `recorder::AudioDeviceInfo` 对齐。 */
export interface AudioDeviceInfo {
  name: string;
  is_default: boolean;
}

/** 与 Rust 侧 `recorder::AudioDeviceList` 对齐。 */
export interface AudioDeviceList {
  inputs: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
}

/** 与 Rust 侧 `recorder::RecordingOptions` 对齐。 */
export interface RecordingOptions {
  micDevice: string | null;
  systemDevice: string | null;
  captureSystem: boolean;
}

/** 与 Rust 侧 `RecordingOutcome` 对齐。 */
export interface RecordingOutcome {
  recording: string;
  directory: string;
  duration_secs: number;
}

/** 与 Rust 侧 `history::MeetingSummary` 对齐（侧栏列表用）。 */
export interface MeetingSummary {
  /** 会议目录绝对路径，同时充当主键。 */
  directory: string;
  title: string;
  /** RFC3339 带时区。 */
  created_at: string;
  /** Unix 秒，排序用。 */
  created_ts: number;
  duration_secs: number;
  /**
   * 转写**是否执行过**（跑完并落了盘，哪怕一个字都没识别出来）。
   *
   * 与 `has_transcript` 刻意分开：没转过 / 被中断是 `false`；
   * 转完了但这段录音里没人声是 `true` 且 `has_transcript` 为 `false`。
   */
  transcribed: boolean;
  /** 转写正文是否非空。 */
  has_transcript: boolean;
  has_summary: boolean;
  /** 是导入的外部音频（而不是本应用录的）。 */
  imported: boolean;
  /** 正文开头，列表预览用。 */
  excerpt: string;
}

/** 与 Rust 侧 `history::MeetingDetail` 对齐。 */
export interface MeetingDetail {
  directory: string;
  title: string;
  created_at: string;
  created_ts: number;
  duration_secs: number;
  /** 转写是否执行过（哪怕没识别出任何文字）。 */
  transcribed: boolean;
  has_summary: boolean;
  audio_file: string | null;
  /** 导入时的原始路径，仅作溯源展示。 */
  source_audio: string | null;
  /** 转写耗时（秒）；没转过写为 null。 */
  transcribe_secs: number | null;
  /** 生成纪要耗时（秒）；没生成过为 null。 */
  summary_secs: number | null;
  /** 转写**实际**使用的推理后端。现在是 CPU，老清单可能是 Vulkan / CUDA。 */
  asr_backend: string | null;
  /** 实际跑推理的设备名，如 NVIDIA GeForce GTX 1060；CPU 后端为 null。 */
  asr_device: string | null;
  segments: TranscriptSegment[];
  transcript_text: string;
  summary_markdown: string;
}

/** `asr-finished` 事件：这次转写实际跑在哪、跑了多久。 */
export interface AsrFinished {
  /** 后端名：现在是 CPU。 */
  backend: string;
  /** 设备名，如 `NVIDIA GeForce GTX 1060`；CPU 后端为 null。 */
  device: string | null;
  /** 转写耗时（秒）。 */
  secs: number;
}

/** `summary-finished` 事件：生成纪要耗时（秒）。 */
export interface SummaryFinished {
  secs: number;
}

/** 与 Rust 侧 `ImportOutcome` 对齐。 */
export interface ImportOutcome {
  directory: string;
  transcript: Transcript;
}
