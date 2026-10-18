import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { asrInfo, getConfig, saveConfig } from "../lib/api";
import { cudaFallbackHint, describeBackend } from "../lib/asr";
import { formatDuration, formatSeconds } from "../lib/format";
import { useSession, type JobPhase } from "../lib/session";
import type { AppConfig, AsrInfo } from "../lib/types";
import AudioLevelMeter from "./AudioLevelMeter";
import DevicePicker from "./DevicePicker";

const AUDIO_EXTENSIONS = ["wav", "mp3", "m4a", "flac", "ogg", "aac"];

const BASE_STAGES = [
  { key: "recording", label: "录音" },
  { key: "saving", label: "保存" },
  { key: "transcribing", label: "转写" },
];
const SUMMARY_STAGE = { key: "summarizing", label: "生成纪要" };
const DONE_STAGE = { key: "done", label: "完成" };

/**
 * 「生成纪要」只在**这一轮确实要生成**时才排进流程条 ——
 * 没配大模型的人不该看到一个永远走不到的阶段。
 */
function stagesFor(withSummary: boolean) {
  return withSummary
    ? [...BASE_STAGES, SUMMARY_STAGE, DONE_STAGE]
    : [...BASE_STAGES, DONE_STAGE];
}

/** 当前阶段在流程条上的位置；不在流程中返回 -1。 */
function stageIndex(phase: JobPhase, withSummary: boolean): number {
  const key = phase === "paused" ? "recording" : phase;
  return stagesFor(withSummary).findIndex((stage) => stage.key === key);
}

interface Props {
  onOpenSettings: () => void;
  onOpenMeeting: (directory: string) => void;
}

export default function RecordView({ onOpenSettings, onOpenMeeting }: Props) {
  const session = useSession();
  const [info, setInfo] = useState<AsrInfo | null>(null);
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [showDevices, setShowDevices] = useState(false);

  useEffect(() => {
    asrInfo()
      .then(setInfo)
      .catch(() => setInfo(null));
    getConfig()
      .then(setConfig)
      .catch(() => setConfig(null));
  }, []);

  /** 改动立即写回配置，下次打开仍是这台设备。 */
  async function updateConfig(patch: Partial<AppConfig>) {
    if (!config) return;
    const next = { ...config, ...patch };
    setConfig(next);
    try {
      await saveConfig(next);
    } catch {
      // 保存失败不阻塞录音：本次录音仍会用界面上的选择。
    }
  }

  /** 选一个已有音频：后端会为它建一个会议目录并归档，所以也会进会议历史。 */
  async function pickAndImport() {
    const selected = await open({
      multiple: false,
      directory: false,
      filters: [{ name: "音频文件", extensions: AUDIO_EXTENSIONS }],
    });
    if (!selected || typeof selected !== "string") return;
    await session.importAudio(selected);
  }

  const { phase } = session;
  const isRecording = phase === "recording";
  const isPaused = phase === "paused";
  const isLive = isRecording || isPaused;
  const isProcessing =
    phase === "saving" || phase === "transcribing" || phase === "summarizing";
  /** 任务已经收尾（正常结束或被用户中断），两种都要给「查看结果 / 再来一场」。 */
  const isFinished = phase === "done" || phase === "cancelled";
  const ready = Boolean(info?.executable_exists && info?.model_exists);
  const stages = stagesFor(session.summaryPlanned);
  const currentStage = stageIndex(phase, session.summaryPlanned);

  // CUDA 包在不匹配的显卡上是**静默**退回 CPU 的，用户只会觉得慢 —— 点名说清楚。
  const cudaFallback = cudaFallbackHint(
    info?.available_backends,
    info?.backend_setting,
    session.lastRun?.backend,
  );

  // 配置加载完成前也默认打开，避免界面先闪一下“关闭”。
  const captureSystem = config?.capture_system ?? true;

  return (
    <div className="h-full overflow-y-auto">
      <div className="flex min-h-full flex-col items-center justify-center gap-5 p-10">
        <div className="w-full max-w-lg rounded-2xl border border-slate-200 bg-white p-8 shadow-sm">
          {isLive && (
            <div className="flex flex-col gap-6">
              <div className="flex items-center justify-between">
                <span className="flex items-center gap-2.5">
                  <span
                    className={`h-2.5 w-2.5 rounded-full ${
                      isPaused ? "bg-amber-500" : "animate-pulse bg-red-500"
                    }`}
                  />
                  <span className="text-sm font-medium text-slate-700">
                    {isPaused ? "已暂停" : "录音中"}
                  </span>
                  {session.capturingSystem && (
                    <span className="rounded-full bg-indigo-50 px-2 py-0.5 text-[11px] text-indigo-600">
                      含电脑声音
                    </span>
                  )}
                </span>
                <span className="font-mono text-2xl tabular-nums text-slate-800">
                  {formatDuration(session.durationSecs)}
                </span>
              </div>

              <div className="flex flex-col gap-3">
                <AudioLevelMeter
                  rms={session.micRms}
                  peak={session.micPeak}
                  active={isRecording}
                  label="麦克风"
                />
                {session.capturingSystem && (
                  <AudioLevelMeter
                    rms={session.systemRms}
                    peak={session.systemPeak}
                    active={isRecording}
                    label="电脑声音"
                  />
                )}
              </div>

              <div className="flex gap-3">
                <button
                  onClick={
                    isPaused ? session.resumeRecording : session.pauseRecording
                  }
                  className="flex-1 rounded-xl border border-slate-300 px-4 py-2.5 text-sm font-medium text-slate-700 transition-colors hover:bg-slate-50"
                >
                  {isPaused ? "继续" : "暂停"}
                </button>
                <button
                  onClick={session.stopRecording}
                  className="flex-1 rounded-xl bg-red-600 px-4 py-2.5 text-sm font-medium text-white transition-colors hover:bg-red-700"
                >
                  停止并转写
                </button>
              </div>
            </div>
          )}

          {isProcessing && (
            <div className="flex flex-col items-center gap-5 py-4">
              <span className="h-8 w-8 animate-spin rounded-full border-2 border-indigo-200 border-t-indigo-600" />
              <p className="text-sm text-slate-600">{session.statusText}</p>
              <p className="text-xs text-slate-400">
                可以切换到其他页面，任务不会中断
              </p>
              {/* 保存 / 转写 / 纪要都可能跑很久，用户得有个退路。
                  中断后按「已中断」处理，不会把这场会议判成失败。 */}
              <button
                onClick={session.cancelJob}
                className="rounded-xl border border-slate-300 px-4 py-2 text-xs text-slate-600 transition-colors hover:border-red-200 hover:bg-red-50 hover:text-red-600"
              >
                停止
              </button>
            </div>
          )}

          {!isLive && !isProcessing && (
            <div className="flex flex-col items-center gap-5">
              <div className="flex h-16 w-16 items-center justify-center rounded-full bg-indigo-50 text-indigo-500">
                <svg
                  width="30"
                  height="30"
                  viewBox="0 0 24 24"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.6"
                  strokeLinecap="round"
                  strokeLinejoin="round"
                >
                  <path d="M12 3v12m0 0a3 3 0 0 0 3-3V6a3 3 0 0 0-6 0v6a3 3 0 0 0 3 3Zm-7-3a7 7 0 0 0 14 0M12 17v4" />
                </svg>
              </div>

              <div className="text-center">
                <h2 className="text-lg font-semibold text-slate-800">
                  {phase === "done"
                    ? "转写完成"
                    : phase === "cancelled"
                      ? "已中断"
                      : "开始记录会议"}
                </h2>
                <p className="mt-1 text-sm text-slate-500">
                  {phase === "done"
                    ? "录音和转写都已归档到会议历史"
                    : phase === "cancelled"
                      ? "任务被中断，已有内容仍然保留在会议历史里"
                      : "本地 FunASR 识别，音频不会上传到任何服务器"}
                </p>
              </div>

              {/* 这一轮到底跑在哪块卡上、各花了多久 —— 设置里填的是「自动」，
                  不显示出来用户就只能猜。中断时可能根本没跑到转写，所以要有 lastRun 才显示。 */}
              {isFinished && session.lastRun && (
                <div className="w-full rounded-xl border border-slate-200 bg-slate-50 px-4 py-3 text-xs text-slate-500">
                  {/* 设备名很长（`Vulkan · NVIDIA GeForce GTX 1060`），
                      和标签挤一行会被截断，所以标签一行、值一行。 */}
                  <div>
                    <span>转写引擎</span>
                    <div className="mt-0.5 font-medium text-slate-700">
                      {describeBackend(
                        session.lastRun.backend,
                        session.lastRun.device,
                      )}
                    </div>
                  </div>
                  <div className="mt-2">
                    <span>耗时</span>
                    <div className="mt-0.5 font-mono text-slate-700">
                      转写 {formatSeconds(session.lastRun.secs)}
                      {session.summarySecs != null && (
                        <> · 纪要 {formatSeconds(session.summarySecs)}</>
                      )}
                      {session.summarySecs != null && session.totalSecs != null && (
                        <> · 合计 {formatSeconds(session.totalSecs)}</>
                      )}
                    </div>
                  </div>
                  {cudaFallback && (
                    <p className="mt-2 rounded-lg bg-amber-50 px-3 py-2 text-amber-700">
                      {cudaFallback}
                    </p>
                  )}
                </div>
              )}

              {isFinished ? (
                <div className="flex w-full gap-3">
                  <button
                    onClick={() =>
                      session.meetingDirectory &&
                      onOpenMeeting(session.meetingDirectory)
                    }
                    disabled={!session.meetingDirectory}
                    className="flex-1 rounded-xl bg-indigo-600 px-5 py-3 text-sm font-medium text-white transition-colors hover:bg-indigo-700 disabled:bg-slate-300"
                  >
                    查看转写结果
                  </button>
                  <button
                    onClick={session.reset}
                    className="flex-1 rounded-xl border border-slate-300 px-5 py-3 text-sm font-medium text-slate-700 transition-colors hover:bg-slate-50"
                  >
                    再录一场
                  </button>
                </div>
              ) : (
                <>
                  <button
                    onClick={() =>
                      session.startRecording({
                        micDevice: config?.mic_device ?? null,
                        systemDevice: config?.system_device ?? null,
                        captureSystem: captureSystem,
                      })
                    }
                    disabled={!ready}
                    className="w-full rounded-xl bg-red-600 px-5 py-3 text-sm font-medium text-white transition-colors hover:bg-red-700 disabled:cursor-not-allowed disabled:bg-slate-300"
                  >
                    开始录音
                  </button>
                  <button
                    onClick={pickAndImport}
                    disabled={!ready}
                    className="text-xs text-slate-500 underline underline-offset-2 transition-colors hover:text-slate-700 disabled:cursor-not-allowed disabled:no-underline"
                  >
                    或者，选择一个已有的音频文件
                  </button>
                </>
              )}

              {session.error && (
                <p className="selectable w-full rounded-lg bg-red-50 px-3 py-2 text-xs text-red-600">
                  {session.error}
                </p>
              )}

              {session.warning && (
                <p className="selectable w-full rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-700">
                  {session.warning}
                </p>
              )}

              {config && (
                <div className="w-full border-t border-slate-100 pt-4">
                  <button
                    onClick={() => setShowDevices((value) => !value)}
                    className="flex w-full items-center justify-between text-xs text-slate-500 transition-colors hover:text-slate-700"
                  >
                    <span className="truncate">
                      麦克风：{config.mic_device ?? "系统默认"}
                      {captureSystem
                        ? ` · 电脑声音：${config.system_device ?? "系统默认"}`
                        : " · 电脑声音：关闭"}
                    </span>
                    <span className="ml-3 shrink-0 text-indigo-600">
                      {showDevices ? "收起" : "更改"}
                    </span>
                  </button>

                  {showDevices && (
                    <div className="mt-4">
                      <DevicePicker config={config} onChange={updateConfig} />
                    </div>
                  )}
                </div>
              )}
            </div>
          )}

          {currentStage >= 0 && (
            <div className="mt-6 flex items-center justify-center border-t border-slate-100 pt-4">
              {stages.map((stage, index) => (
                <span key={stage.key} className="flex items-center">
                  {index > 0 && <span className="mx-2 h-px w-5 bg-slate-200" />}
                  <span
                    className={`flex items-center gap-1.5 text-xs ${
                      index === currentStage
                        ? "font-medium text-indigo-600"
                        : index < currentStage
                          ? "text-emerald-600"
                          : "text-slate-400"
                    }`}
                  >
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${
                        index === currentStage
                          ? "bg-indigo-500"
                          : index < currentStage
                            ? "bg-emerald-500"
                            : "bg-slate-300"
                      }`}
                    />
                    {stage.label}
                  </span>
                </span>
              ))}
            </div>
          )}
        </div>

        <div className="w-full max-w-lg rounded-xl border border-slate-200 bg-white px-4 py-3 text-xs text-slate-500">
          <div className="flex items-center justify-between gap-3">
            <span>后端设置</span>
            <span className="font-mono text-slate-700">
              {info?.backend_setting ?? "—"}
            </span>
          </div>
          <div className="mt-2 flex items-center justify-between gap-3">
            <span>运行状态</span>
            {ready ? (
              <span className="text-emerald-600">就绪</span>
            ) : (
              <button
                onClick={onOpenSettings}
                className="text-amber-600 underline underline-offset-2"
              >
                未就绪，去设置
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
