import { invoke } from "@tauri-apps/api/core";
import type {
  AdjustmentEntry,
  AppConfig,
  AppPaths,
  AsrInfo,
  AudioDeviceList,
  ImportOutcome,
  MeetingDetail,
  JobSnapshot,
  MeetingSummary,
  SummaryVersion,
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

/** 中断指定任务；不传 id 时中断所有任务。幂等。 */
export const cancelJob = (id?: number) =>
  invoke<void>("cancel_job", { id: id ?? null });

/** 当前 ASR 运行信息（设置页自检用）。 */
export const asrInfo = () => invoke<AsrInfo>("asr_info");


/** 内置的会议纪要提示词（设置页「恢复默认」用）。 */
export const summaryPromptDefault = () =>
  invoke<string>("summary_prompt_default");

/** 转写一场会议（读目录里清单记录的音频，转写完落盘并入库）。 */
/**
 * 转写一场会议。
 *
 * `manual = true` 表示由详情页手动发起：后端会把任务登记进侧栏、并发
 * `job-started` / `job-finished`，切页后还能找回。录音与导入流水线不传。
 */
export interface TranscribeOptions {
  diarize: boolean;
  speakers: number;
}

export const transcribeMeeting = (
  directory: string,
  manual = false,
  options?: TranscribeOptions,
) =>
  invoke<Transcript>("transcribe_meeting", {
    directory,
    manual,
    diarize: options?.diarize ?? false,
    speakers: options?.speakers ?? 3,
  });

/** 导入一个外部音频：建会议目录、拷贝音频、转写、入库。 */
export const importAudio = (audioPath: string, options?: TranscribeOptions) =>
  invoke<ImportOutcome>("import_audio", {
    audioPath,
    diarize: options?.diarize ?? false,
    speakers: options?.speakers ?? 3,
  });

/** 生成会议纪要（调设置里配的 OpenAI 兼容端点），返回 Markdown。 */
/**
 * `references` 是可选参考文档路径（md / txt / docx 等），`notes` 是直接粘贴的文字；
 * 后端提取正文后作为本次会议的主题 / 背景资料随转写一起交给大模型。
 */
export const generateSummary = (
  directory: string,
  manual = false,
  references?: string[],
  notes?: string[],
  promptOverride?: string | null,
) =>
  invoke<string>("generate_summary", {
    directory,
    manual,
    references: references && references.length > 0 ? references : null,
    notes: notes && notes.length > 0 ? notes : null,
    promptOverride:
      promptOverride && promptOverride.trim() ? promptOverride : null,
  });

/** 详情页手动发起纪要生成（任务会登记到侧栏）。 */
export const summarizeMeeting = (
  directory: string,
  manual = true,
  references?: string[],
  notes?: string[],
  promptOverride?: string | null,
) => generateSummary(directory, manual, references, notes, promptOverride);

/**
 * 对话调整当前纪要：按 instruction 修订上一份纪要并返回新的 Markdown。
 * 旧版本会被归档到历史版本；references / notes 是会议背景资料（可选）。
 */
export const refineSummary = (
  directory: string,
  instruction: string,
  manual = true,
  references?: string[],
  notes?: string[],
) =>
  invoke<string>("refine_summary", {
    directory,
    instruction,
    manual,
    references: references && references.length > 0 ? references : null,
    notes: notes && notes.length > 0 ? notes : null,
  });

/** 当前所有后台任务；窗口重载后用它恢复任务条。 */
export const jobState = () => invoke<JobSnapshot[]>("job_state");

/** 某场会议的「对话调整纪要」历史记录（重启应用后仍在）。 */
export const listAdjustments = (directory: string) =>
  invoke<AdjustmentEntry[]>("list_adjustments", { directory });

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
/**
 * 导出会议。`summaryVersion` 非空时用那一版历史纪要的正文，
 * 转写仍是当前稿。
 */
export const exportMeeting = (
  directory: string,
  target: string,
  summaryVersion: string | null = null,
) => invoke<void>("export_meeting", { directory, target, summaryVersion });

/** 录音时在任务栏图标上叠红点（Windows），停止时清除；失败静默。 */
export const setRecordingBadge = (active: boolean) =>
  invoke<void>("set_recording_badge", { active });

/** 复制全文用的纯文本：`[00:01:12] 说话人 1：正文`，一行一段。 */
export const transcriptText = (directory: string) =>
  invoke<string>("transcript_text", { directory });

/** 历史纪要版本列表（最新在前）。 */
export const listSummaryVersions = (directory: string) =>
  invoke<SummaryVersion[]>("list_summary_versions", { directory });

/** 读某一版历史纪要的正文。 */
export const getSummaryVersion = (directory: string, file: string) =>
  invoke<string>("get_summary_version", { directory, file });

/** 删掉某一版历史纪要（不动当前版本）。 */
export const deleteSummaryVersion = (directory: string, file: string) =>
  invoke<void>("delete_summary_version", { directory, file });

/** 删除整场会议（目录 + 索引）。 */
export const deleteMeeting = (directory: string) =>
  invoke<void>("delete_meeting", { directory });

/** 在资源管理器里定位会议目录。 */
export const revealMeetingFolder = (directory: string) =>
  invoke<void>("reveal_meeting_folder", { directory });
