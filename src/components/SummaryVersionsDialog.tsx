import { useEffect, useMemo, useState } from "react";
import { confirm, save } from "@tauri-apps/plugin-dialog";
import {
  deleteSummaryVersion,
  exportMeeting,
  getSummaryVersion,
  listSummaryVersions,
} from "../lib/api";
import type { SummaryVersion } from "../lib/types";

interface Props {
  directory: string;
  /** 会议标题，导出时用作默认文件名。 */
  title: string;
  /** 当前 `summary.md` 的正文（父组件已经读过了，不必再请求一次）。 */
  currentSummary: string;
  onClose: () => void;
  /** 删除版本后通知父组件刷新数量 / 详情。 */
  onChanged: () => void;
}

/** 标题里 Windows 不允许的字符换成空格，避免保存对话框里出现非法默认名。 */
function safeFileName(title: string): string {
  const cleaned = title
    .replace(/[<>:"/\\|?*\u0000-\u001f]/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/[. ]+$/, "");
  return cleaned || "会议";
}

function stamp(): string {
  const now = new Date();
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}-${pad(now.getHours())}${pad(now.getMinutes())}`;
}

/**
 * 历史纪要版本。
 *
 * 每次「重新生成」都会把上一版归档到会议目录的 `summaries/`，这里只负责
 * 列出来、看 / 复制 / 导出 / 删。当前版本固定在第一行 —— 它不是「历史」，
 * 但用户需要在这里确认「现在这一版是哪一版」。
 */
export default function SummaryVersionsDialog({
  directory,
  title,
  currentSummary,
  onClose,
  onChanged,
}: Props) {
  const [versions, setVersions] = useState<SummaryVersion[]>([]);
  /** `null` = 当前版本；否则是 `summaries/` 下的文件名。 */
  const [selected, setSelected] = useState<string | null>(null);
  const [preview, setPreview] = useState(currentSummary);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState<"" | "loading" | "exporting" | "deleting">("");
  const [copied, setCopied] = useState(false);

  const refresh = useMemo(
    () => async () => {
      try {
        setVersions(await listSummaryVersions(directory));
      } catch (err) {
        setError(String(err));
      }
    },
    [directory],
  );

  useEffect(() => {
    refresh();
  }, [refresh]);

  const currentChars = currentSummary.trim().length;
  const selectedMeta = versions.find((version) => version.file === selected);
  const chars = selected === null ? currentChars : (selectedMeta?.chars ?? 0);

  async function select(file: string | null) {
    setError("");
    setCopied(false);
    setSelected(file);
    if (file === null) {
      setPreview(currentSummary);
      return;
    }
    setBusy("loading");
    try {
      setPreview(await getSummaryVersion(directory, file));
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  async function copy() {
    try {
      await navigator.clipboard.writeText(preview);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch (err) {
      setError(String(err));
    }
  }

  async function exportAs(format: "md" | "docx") {
    setError("");
    const suffix = selected === null ? "当前纪要" : selected.replace(/\.md$/i, "");
    const target = await save({
      title: "导出纪要",
      defaultPath: `${safeFileName(title)}-${suffix}-${stamp()}.${format}`,
      filters: [
        {
          name: format === "docx" ? "Word 文档" : "Markdown",
          extensions: [format],
        },
      ],
    });
    if (!target) return;
    setBusy("exporting");
    try {
      await exportMeeting(directory, target, selected);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  async function remove() {
    if (!selected) return;
    const confirmed = await confirm(`这一版纪要会被永久删除：${selected}`, {
      title: "删除历史版本",
      kind: "warning",
      okLabel: "删除",
      cancelLabel: "取消",
    });
    if (!confirmed) return;
    setBusy("deleting");
    try {
      await deleteSummaryVersion(directory, selected);
      await refresh();
      await select(null);
      onChanged();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  return (
    <div
      className="fixed inset-0 z-40 flex items-center justify-center bg-slate-900/40 p-6"
      role="dialog"
      aria-modal="true"
      onClick={onClose}
    >
      <div
        className="flex h-[80vh] w-full max-w-4xl flex-col overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-2xl"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-slate-200 px-5 py-3">
          <div>
            <h2 className="text-sm font-semibold text-slate-700">历史版本</h2>
            <p className="mt-0.5 text-xs text-slate-400">
              每次重新生成纪要，上一版会自动存到这里。
            </p>
          </div>
          <button
            onClick={onClose}
            className="rounded-lg px-2 py-1 text-sm text-slate-400 hover:bg-slate-100 hover:text-slate-600"
          >
            关闭
          </button>
        </div>

        <div className="flex min-h-0 flex-1">
          <div className="w-64 shrink-0 overflow-y-auto border-r border-slate-200 p-2">
            <button
              onClick={() => select(null)}
              className={`mb-1 w-full rounded-lg px-3 py-2 text-left ${
                selected === null ? "bg-indigo-50 text-indigo-700" : "hover:bg-slate-50"
              }`}
            >
              <span className="block text-xs font-medium">当前版本</span>
              <span className="block text-[11px] text-slate-400">{currentChars} 字</span>
            </button>

            {versions.map((version) => (
              <button
                key={version.file}
                onClick={() => select(version.file)}
                className={`mb-1 w-full rounded-lg px-3 py-2 text-left ${
                  selected === version.file
                    ? "bg-indigo-50 text-indigo-700"
                    : "hover:bg-slate-50"
                }`}
              >
                <span className="block text-xs">{version.created_at}</span>
                <span className="block text-[11px] text-slate-400">{version.chars} 字</span>
              </button>
            ))}

            {versions.length === 0 && (
              <p className="px-3 py-4 text-[11px] leading-relaxed text-slate-400">
                还没有历史版本。重新生成一次纪要，旧的那份就会出现在这里。
              </p>
            )}
          </div>

          <div className="flex min-w-0 flex-1 flex-col">
            <div className="min-h-0 flex-1 overflow-y-auto p-5">
              {busy === "loading" ? (
                <p className="text-xs text-slate-400">正在读取…</p>
              ) : preview.trim() ? (
                <pre className="selectable whitespace-pre-wrap text-sm leading-relaxed text-slate-700">
                  {preview}
                </pre>
              ) : (
                <p className="text-xs text-slate-400">这一版是空的。</p>
              )}
            </div>

            {error && (
              <p className="border-t border-red-100 bg-red-50 px-5 py-2 text-xs text-red-600">
                {error}
              </p>
            )}

            <div className="flex flex-wrap items-center gap-2 border-t border-slate-200 px-5 py-3">
              <span className="mr-auto text-[11px] text-slate-400">
                {selected === null ? "当前版本" : selectedMeta?.created_at} · {chars} 字
              </span>
              <button
                onClick={copy}
                disabled={!preview.trim()}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 hover:bg-slate-50 disabled:cursor-not-allowed disabled:text-slate-300"
              >
                {copied ? "已复制" : "复制"}
              </button>
              <button
                onClick={() => exportAs("md")}
                disabled={!preview.trim() || busy !== ""}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 hover:bg-slate-50 disabled:cursor-not-allowed disabled:text-slate-300"
              >
                导出 Markdown
              </button>
              <button
                onClick={() => exportAs("docx")}
                disabled={!preview.trim() || busy !== ""}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 hover:bg-slate-50 disabled:cursor-not-allowed disabled:text-slate-300"
              >
                导出 Word
              </button>
              <button
                onClick={remove}
                disabled={selected === null || busy !== ""}
                title={selected === null ? "当前版本不能删；删掉旧版后再生成即可替换" : undefined}
                className="rounded-lg border border-red-200 px-3 py-1.5 text-xs text-red-600 hover:bg-red-50 disabled:cursor-not-allowed disabled:border-slate-200 disabled:text-slate-300"
              >
                删除
              </button>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}
