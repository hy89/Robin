import { useEffect, useState } from "react";
import { getConfig } from "../lib/api";
import { useSession } from "../lib/session";

/**
 * 转写前的选项框。
 *
 * 三个入口共用：停止录音 / 导入音频 / 详情页重新转写。
 * 为什么放在这里问而不是设置里：**只有用户当场知道这场会有几个人**，
 * 而人数是分离质量的关键（实测自动猜人数会分出几十个幽灵说话人）。
 */
export default function TranscribeOptionsDialog() {
  const session = useSession();
  const prompt = session.transcribePrompt;
  // 默认勾选，和 `config.diarize` 的默认值保持一致；配置读回来后以配置为准。
  const [enabled, setEnabled] = useState(true);
  const [speakers, setSpeakers] = useState("3");
  const [busy, setBusy] = useState(false);

  // 每次打开都重新读配置：预填上一次的勾选与人数，但不会替用户决定。
  useEffect(() => {
    if (!prompt) return;
    let alive = true;
    getConfig()
      .then((config) => {
        if (!alive) return;
        setEnabled(config.diarize);
        setSpeakers(String(config.diarize_speakers || 3));
      })
      .catch(() => {});
    setBusy(false);
    return () => {
      alive = false;
    };
  }, [prompt]);

  if (!prompt) return null;

  const count = Math.min(20, Math.max(1, Number(speakers) || 3));
  const title =
    prompt.kind === "recording"
      ? "录音已保存"
      : prompt.kind === "import"
        ? "导入音频"
        : "重新转写";
  const subtitle =
    prompt.kind === "recording"
      ? "选择转写方式，稍后也可以从会议详情页补转"
      : prompt.kind === "import"
        ? "选择转写方式后再开始导入"
        : "可以顺便改人数，比如上次填错了";
  const confirmLabel =
    prompt.kind === "import" ? "开始导入" : "开始转写";
  const cancelLabel = prompt.kind === "import" ? "取消" : "稍后转写";

  async function confirm() {
    setBusy(true);
    await session.confirmTranscribe({ diarize: enabled, speakers: count });
    setBusy(false);
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/40 p-6"
      role="dialog"
      aria-modal="true"
    >
      <div className="w-full max-w-md rounded-2xl border border-slate-200 bg-white p-6 shadow-2xl">
        <h2 className="text-base font-semibold text-slate-800">{title}</h2>
        <p className="mt-1 text-xs text-slate-400">{subtitle}</p>

        <div className="mt-5 space-y-3">
          <label className="flex items-start gap-3 rounded-xl border border-slate-200 p-3">
            <input
              type="checkbox"
              className="mt-0.5"
              checked={enabled}
              onChange={(event) => setEnabled(event.target.checked)}
            />
            <span>
              <span className="block text-sm text-slate-700">区分说话人</span>
              <span className="block text-xs text-slate-400">
                给每段标上「说话人 1/2/3」。22 分钟的录音约多等 2~3 分钟。
              </span>
            </span>
          </label>

          <div className={enabled ? "" : "opacity-40"}>
            <label className="flex items-center justify-between gap-4 rounded-xl border border-slate-200 p-3">
              <span>
                <span className="block text-sm text-slate-700">会议人数</span>
                <span className="block text-xs text-slate-400">
                  按实际人数填，估错了会把人合在一起或拆开
                </span>
              </span>
              <input
                type="number"
                min={1}
                max={20}
                value={speakers}
                disabled={!enabled}
                onChange={(event) => setSpeakers(event.target.value)}
                className="w-20 rounded-lg border border-slate-200 px-3 py-1.5 text-center text-sm outline-none focus:border-indigo-400 disabled:bg-slate-50"
              />
            </label>
          </div>

          {enabled && (
            <p className="text-[11px] leading-relaxed text-slate-400">
              纯 CPU 运行：大致是转写耗时的 3 倍。人数填 1 就只是把所有人标成同一个人，
              没有意义，一般 2~6。
            </p>
          )}
        </div>

        <div className="mt-6 flex justify-end gap-2">
          <button
            type="button"
            onClick={session.cancelTranscribePrompt}
            disabled={busy}
            className="rounded-lg border border-slate-200 px-4 py-2 text-sm text-slate-600 hover:bg-slate-50 disabled:opacity-50"
          >
            {cancelLabel}
          </button>
          <button
            type="button"
            onClick={confirm}
            disabled={busy}
            className="rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white hover:bg-indigo-700 disabled:opacity-60"
          >
            {busy ? "正在开始…" : confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
