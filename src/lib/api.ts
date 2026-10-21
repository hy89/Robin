import { invoke } from "@tauri-apps/api/core";
import type {
  AppConfig,
  AppPaths,
  AsrInfo,
  AudioDeviceList,
  ImportOutcome,
  MeetingDetail,
  MeetingSummary,
  Qwen3Status,
  RecordingOptions,
  RecordingOutcome,
  RecordingSnapshot,
  Transcript,
} from "./types";

/** 读取配置。 */
export const getConfig = () => invoke<AppConfig>("get_config");

/** 保存配置（注意参数名 appConfig 对应 Rust 的 app_config）。 */
export const saveConfig = (appConfig: AppConfig) =>
  invoke<void>("save_config", { appConfig });

/** 界面要展示的几个数据位置（安装目录 / 会议目录 / 日志目录 / 配置目录）。 */
export const appPaths = () => invoke<AppPaths>("app_paths");

/** 在资源管理器里打开日志文件夹。 */
export const revealLogFolder = () => invoke<void>("reveal_log_folder");

/** 直接打开当前这个日志文件（出错弹窗上挂的就是它）。 */
export const openLogFile = () => invoke<void>("open_log_file");

/** 中断当前正在跑的转写 / 纪要。幂等。 */
export const cancelJob = () => invoke<void>("cancel_job");

/** 当前 ASR 运行信息（设置页自检用）。 */
export const asrInfo = () => invoke<AsrInfo>("asr_info");

/** Qwen3 模型的下载状态（不联网，只看磁盘）。 */
export const qwen3Status = () => invoke<Qwen3Status>("qwen3_status");

/** 下载 Qwen3 模型；进度走 `qwen3-progress` 事件。可重复调用，已下完的文件会跳过。 */
export const qwen3Download = () => invoke<void>("qwen3_download");

/** 删除已下载的 Qwen3 模型。 */
export const qwen3Delete = () => invoke<void>("qwen3_delete");

/** 内置的会议纪要提示词（设置页「恢复默认」用）。 */
export const summaryPromptDefault = () =>
  invoke<string>("summary_prompt_default");

/** 转写一场会议（读目录里清单记录的音频，转写完落盘并入库）。 */
export const transcribeMeeting = (directory: string) =>
  invoke<Transcript>("transcribe_meeting", { directory });

/** 导入一个外部音频：建会议目录、拷贝音频、转写、入库。 */
export const importAudio = (audioPath: string) =>
  invoke<ImportOutcome>("import_audio", { audioPath });

/** 生成会议纪要（调设置里配的 OpenAI 兼容端点），返回 Markdown。 */
export const generateSummary = (directory: string) =>
  invoke<string>("generate_summary", { directory });

/** 列出可选的麦克风与扬声器设备。 */
export const listAudioDevices = () =>
  invoke<AudioDeviceList>("list_audio_devices");

/** 开始录音（新建会议目录）。设备选择由界面传入。 */
export const startRecording = (options: RecordingOptions) =>
  invoke<void>("start_recording", { options });

/** 停止录音并落盘，返回本次产物路径。 */
export const stopRecording = () => invoke<RecordingOutcome>("stop_recording");

export const pauseRecording = () => invoke<void>("pause_recording");

export const resumeRecording = () => invoke<void>("resume_recording");

/** 当前录音状态（切页/重挂载后重新对齐用）。 */
export const recordingState = () =>
  invoke<RecordingSnapshot>("recording_state");

/** 会议列表，时间倒序；query 非空时按标题 + 正文过滤。 */
export const listMeetings = (query?: string) =>
  invoke<MeetingSummary[]>("list_meetings", { query: query ?? null });

/** 一场会议的详情。 */
export const getMeeting = (directory: string) =>
  invoke<MeetingDetail>("get_meeting", { directory });

/** 改会议标题。 */
export const renameMeeting = (directory: string, title: string) =>
  invoke<void>("rename_meeting", { directory, title });

/** 把一场会议导成 Markdown 写到 target（路径由保存对话框给出）。 */
export const exportMeeting = (directory: string, target: string) =>
  invoke<void>("export_meeting", { directory, target });

/** 删除整场会议（目录 + 索引）。 */
export const deleteMeeting = (directory: string) =>
  invoke<void>("delete_meeting", { directory });

/** 在资源管理器里定位会议目录。 */
export const revealMeetingFolder = (directory: string) =>
  invoke<void>("reveal_meeting_folder", { directory });
