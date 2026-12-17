import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { asrInfo, getConfig, saveConfig } from "../lib/api";
import { formatDuration } from "../lib/format";
import { useSession } from "../lib/session";
import type { AppConfig, AsrInfo } from "../lib/types";
import AudioLevelMeter from "./AudioLevelMeter";
import DevicePicker from "./DevicePicker";

const AUDIO_EXTENSIONS = ["wav", "mp3", "m4a", "flac", "ogg", "aac"];

interface Props {
  onOpenSettings: () => void;
  onOpenMeeting: (directory: string) => void;
}

export default function RecordView({ onOpenSettings, onOpenMeeting }: Props) {
  const session = useSession();
  const [info, setInfo] = useState<AsrInfo | null>(null);
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [showDevices, setShowDevices] = useState(false);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    asrInfo()
      .then(setInfo)
      .catch(() => setInfo(null));
    getConfig()
      .then(setConfig)
      .catch(() => setConfig(null));
  }, []);

  // 后台任务列表里的「已运行 N 秒」需要每秒刷新；没有任务时不空转。
  useEffect(() => {
    if (session.tasks.length === 0) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [session.tasks.length]);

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
  const isSaving = phase === "saving";
  const ready = Boolean(info?.executable_exists && info?.model_exists);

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

          {isSaving && (
            <div className="flex flex-col items-center gap-5 py-4">
              <span className="h-8 w-8 animate-spin rounded-full border-2 border-indigo-200 border-t-indigo-600" />
              <p className="text-sm text-slate-600">{session.statusText}</p>
            </div>
          )}

          {!isLive && !isSaving && (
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
                  {phase === "error" ? "出错了" : "开始记录会议"}
                </h2>
                <p className="mt-1 text-sm text-slate-500">
                  本地转写，音频不会上传到任何服务器
                </p>
              </div>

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

              {session.statusText && (
                <p className="w-full rounded-lg bg-slate-50 px-3 py-2 text-xs text-slate-500">
                  {session.statusText}
                </p>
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
        </div>

        {session.tasks.length > 0 && (
          <div className="w-full max-w-lg rounded-xl border border-slate-200 bg-white px-4 py-3">
            <p className="mb-2 text-xs font-medium text-slate-500">
              后台处理中（可以继续录音，任务不会中断）
            </p>
            <ul className="space-y-2">
              {session.tasks.map((task) => {
                const elapsed = Math.max(
                  0,
                  Math.floor((now - task.startedAt) / 1000),
                );
                const action =
                  task.kind === "summary"
                    ? "生成纪要中"
                    : task.stage === "diarize"
                      ? "区分说话人中"
                      : "转写中";
                const progress =
                  task.progress && task.progress.total > 1
                    ? ` · ${task.progress.current}/${task.progress.total}`
                    : "";
                return (
                  <li
                    key={task.id}
                    className="flex items-center gap-3 rounded-lg bg-indigo-50/70 px-3 py-2"
                  >
                    <span className="h-3.5 w-3.5 shrink-0 animate-spin rounded-full border-2 border-indigo-200 border-t-indigo-600" />
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="truncate text-xs text-indigo-700">
                          {action} · {task.title}
                        </span>
                        <span className="ml-auto shrink-0 font-mono text-xs text-indigo-600">
                          {formatDuration(elapsed)}
                          {progress}
                        </span>
                      </div>
                      <button
                        onClick={() => onOpenMeeting(task.directory)}
                        className="mt-0.5 text-[11px] text-indigo-600/80 underline underline-offset-2 hover:text-indigo-700"
                      >
                        查看这场会议
                      </button>
                    </div>
                    <button
                      onClick={() => session.cancelTask(task.id)}
                      className="shrink-0 rounded-lg border border-slate-300 px-2.5 py-1 text-[11px] text-slate-600 transition-colors hover:border-red-200 hover:bg-red-50 hover:text-red-600"
                    >
                      停止
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        )}

        <div className="w-full max-w-lg rounded-xl border border-slate-200 bg-white px-4 py-3 text-xs text-slate-500">
          <div className="flex items-center justify-between gap-3">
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
