import { useEffect, useState } from "react";
import { getConfig, summaryPromptDefault } from "../lib/api";

interface Props {
  /** 确认按钮文案（重新生成 / 生成纪要）。 */
  actionLabel: string;
  onCancel: () => void;
  onConfirm: (promptOverride: string | null) => void | Promise<void>;
}

/**
 * 生成会议纪要前修改本次提示词的弹窗。
 *
 * 预填「设置」里当前的提示词（没填过则是内置默认），用户可以临时改一版
 * 只对这一次生成生效；不会改动设置里保存的默认提示词。
 */
export default function SummaryPromptDialog({
  actionLabel,
  onCancel,
  onConfirm,
}: Props) {
  const [value, setValue] = useState("");
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let alive = true;
    (async () => {
      try {
        const config = await getConfig();
        const current = config.summary_prompt.trim();
        if (current) {
          if (alive) setValue(current);
        } else {
          const fallback = await summaryPromptDefault();
          if (alive) setValue(fallback);
        }
      } catch (err) {
        try {
          const fallback = await summaryPromptDefault();
          if (alive) setValue(fallback);
        } catch {
          if (alive) setError("读取提示词失败：" + String(err));
        }
      } finally {
        if (alive) setLoading(false);
      }
    })();
    return () => {
      alive = false;
    };
  }, []);

  async function restoreDefault() {
    try {
      setValue(await summaryPromptDefault());
      setError("");
    } catch (err) {
      setError(String(err));
    }
  }

  async function confirm() {
    if (busy || loading) return;
    setBusy(true);
    const trimmed = value.trim();
    await onConfirm(trimmed ? trimmed : null);
    setBusy(false);
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/40 p-6"
      role="dialog"
      aria-modal="true"
    >
      <div className="flex max-h-[85vh] w-full max-w-xl flex-col rounded-2xl border border-slate-200 bg-white p-6 shadow-2xl">
        <h2 className="text-base font-semibold text-slate-800">
          本次纪要提示词
        </h2>
        <p className="mt-1 text-xs text-slate-400">
          可以临时修改提示词，只对这一次生效；不会修改「设置」里保存的默认提示词。
        </p>

        {loading ? (
          <div className="flex items-center justify-center py-16 text-xs text-slate-400">
            正在读取当前提示词…
          </div>
        ) : (
          <textarea
            value={value}
            onChange={(event) => setValue(event.target.value)}
            rows={12}
            spellCheck={false}
            className="mt-4 min-h-0 flex-1 resize-none overflow-y-auto rounded-xl border border-slate-200 p-3 text-xs leading-relaxed text-slate-700 outline-none focus:border-indigo-400"
          />
        )}

        {error && (
          <p className="mt-2 rounded-lg bg-red-50 px-3 py-2 text-xs text-red-600">
            {error}
          </p>
        )}

        <div className="mt-4 flex items-center justify-between gap-2">
          <button
            type="button"
            onClick={restoreDefault}
            disabled={loading || busy}
            className="rounded-lg border border-slate-200 px-3 py-2 text-xs text-slate-500 transition-colors hover:bg-slate-50 disabled:opacity-50"
          >
            恢复内置默认
          </button>
          <div className="flex gap-2">
            <button
              type="button"
              onClick={onCancel}
              disabled={busy}
              className="rounded-lg border border-slate-200 px-4 py-2 text-sm text-slate-600 transition-colors hover:bg-slate-50 disabled:opacity-50"
            >
              取消
            </button>
            <button
              type="button"
              onClick={() => void confirm()}
              disabled={loading || busy}
              className="rounded-lg bg-indigo-600 px-4 py-2 text-sm font-medium text-white transition-colors hover:bg-indigo-700 disabled:opacity-60"
            >
              {busy ? "正在开始…" : actionLabel}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
