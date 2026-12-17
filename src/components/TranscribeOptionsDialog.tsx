import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { getConfig } from "../lib/api";
import { useSession } from "../lib/session";

const DOC_EXTENSIONS = [
  "md",
  "markdown",
  "txt",
  "docx",
  "csv",
  "tsv",
  "json",
  "log",
  "yaml",
  "yml",
];

/**
 * 转写前的选项框。
 *
 * 三个入口共用：停止录音 / 导入音频 / 详情页重新转写。
 * 为什么放在这里问而不是设置里：**只有用户当场知道这场会有几个人**，
 * 而人数是分离质量的关键（实测自动猜人数会分出几十个幽灵说话人）。
 *
 * 录音 / 导入还会在这里问「会议背景资料」：转写完成后要自动生成纪要时，
 * 不用等去会议历史再补，可以当场上传主题文档或直接粘贴文字。
 */
export default function TranscribeOptionsDialog() {
  const session = useSession();
  const prompt = session.transcribePrompt;
  // 默认勾选，和 `config.diarize` 的默认值保持一致；配置读回来后以配置为准。
  const [enabled, setEnabled] = useState(true);
  const [speakers, setSpeakers] = useState("3");
  const [busy, setBusy] = useState(false);
  const [autoSummary, setAutoSummary] = useState(false);
  const [references, setReferences] = useState<string[]>([]);
  const [notes, setNotes] = useState<string[]>([]);
  const [pasting, setPasting] = useState(false);
  const [pasteDraft, setPasteDraft] = useState("");

  // 每次打开都重新读配置：预填上一次的勾选与人数，但不会替用户决定。
  useEffect(() => {
    if (!prompt) return;
    let alive = true;
    setReferences([]);
    setNotes([]);
    setPasting(false);
    setPasteDraft("");
    getConfig()
      .then((config) => {
        if (!alive) return;
        setEnabled(config.diarize);
        setSpeakers(String(config.diarize_speakers || 3));
        setAutoSummary(Boolean(config.generate_summary && config.api_key.trim()));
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

  async function pickReferences() {
    const selected = await open({
      multiple: true,
      directory: false,
      filters: [{ name: "参考文档", extensions: DOC_EXTENSIONS }],
    });
    if (!selected) return;
    const list = Array.isArray(selected) ? selected : [selected];
    setReferences((previous) => Array.from(new Set([...previous, ...list])));
  }

  function addPastedNote() {
    const text = pasteDraft.trim();
    if (!text) return;
    setNotes((previous) => [...previous, text]);
    setPasteDraft("");
    setPasting(false);
  }

  function removeNote(index: number) {
    setNotes((previous) => previous.filter((_, i) => i !== index));
  }

  function referenceName(path: string): string {
    return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
  }

  async function confirm() {
    if (!prompt) return;
    setBusy(true);
    await session.confirmTranscribe({
      diarize: enabled,
      speakers: count,
      references,
      notes,
    });
    setBusy(false);
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/40 p-6"
      role="dialog"
      aria-modal="true"
    >
      <div className="max-h-[85vh] w-full max-w-lg overflow-y-auto rounded-2xl border border-slate-200 bg-white p-6 shadow-2xl">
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

          {prompt.kind !== "retranscribe" &&
            (autoSummary ? (
              <div className="rounded-xl border border-slate-200 p-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-sm text-slate-700">
                    会议背景资料（可选）
                  </span>
                  <div className="flex gap-1.5">
                    <button
                      type="button"
                      onClick={pickReferences}
                      className="rounded-md border border-dashed border-slate-300 px-2 py-0.5 text-[11px] text-indigo-600 transition-colors hover:border-indigo-300 hover:bg-indigo-50"
                    >
                      + 上传文档
                    </button>
                    <button
                      type="button"
                      onClick={() => setPasting((value) => !value)}
                      className="rounded-md border border-dashed border-slate-300 px-2 py-0.5 text-[11px] text-indigo-600 transition-colors hover:border-indigo-300 hover:bg-indigo-50"
                    >
                      {pasting ? "收起粘贴框" : "+ 粘贴内容"}
                    </button>
                  </div>
                </div>
                <p className="mt-1 text-[11px] leading-relaxed text-slate-400">
                  支持 md / txt / docx 等文本类文档，也可以直接粘贴会议主题或背景文字；
                  转写完成后自动生成纪要时会一并发给大模型。
                </p>

                {(references.length > 0 || notes.length > 0) && (
                  <div className="mt-2 flex flex-wrap gap-1.5">
                    {references.map((path) => (
                      <span
                        key={path}
                        title={path}
                        className="flex max-w-[13rem] items-center gap-1 rounded-md bg-slate-50 px-2 py-0.5 text-[11px] text-slate-600 ring-1 ring-slate-200"
                      >
                        <span className="truncate">{referenceName(path)}</span>
                        <button
                          type="button"
                          aria-label="移除文档"
                          onClick={() =>
                            setReferences((previous) =>
                              previous.filter((item) => item !== path),
                            )
                          }
                          className="shrink-0 text-slate-400 hover:text-red-500"
                        >
                          ×
                        </button>
                      </span>
                    ))}
                    {notes.map((note, index) => (
                      <span
                        key={"note-" + index}
                        title={note}
                        className="flex max-w-[13rem] items-center gap-1 rounded-md bg-slate-50 px-2 py-0.5 text-[11px] text-slate-600 ring-1 ring-slate-200"
                      >
                        <span className="truncate">粘贴内容 {index + 1}</span>
                        <button
                          type="button"
                          aria-label="移除粘贴内容"
                          onClick={() => removeNote(index)}
                          className="shrink-0 text-slate-400 hover:text-red-500"
                        >
                          ×
                        </button>
                      </span>
                    ))}
                  </div>
                )}

                {pasting && (
                  <div className="mt-2 rounded-lg border border-slate-200 bg-white p-2">
                    <textarea
                      value={pasteDraft}
                      onChange={(event) => setPasteDraft(event.target.value)}
                      rows={4}
                      placeholder="粘贴本次会议的主题、议程或背景资料…"
                      className="w-full resize-y rounded-md border border-slate-200 p-2 text-xs leading-relaxed text-slate-700 outline-none focus:border-indigo-400"
                    />
                    <div className="mt-2 flex justify-end gap-2">
                      <button
                        type="button"
                        onClick={() => {
                          setPasting(false);
                          setPasteDraft("");
                        }}
                        className="rounded-md border border-slate-200 px-3 py-1 text-[11px] text-slate-500 transition-colors hover:bg-slate-50"
                      >
                        取消
                      </button>
                      <button
                        type="button"
                        onClick={addPastedNote}
                        disabled={!pasteDraft.trim()}
                        className="rounded-md bg-indigo-600 px-3 py-1 text-[11px] font-medium text-white transition-colors hover:bg-indigo-700 disabled:cursor-not-allowed disabled:bg-slate-300"
                      >
                        添加
                      </button>
                    </div>
                  </div>
                )}
              </div>
            ) : (
              <p className="text-[11px] leading-relaxed text-slate-400">
                本次不会自动生成纪要；转写完成后可在会议纪要页添加会议背景资料再生成。
              </p>
            ))}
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
