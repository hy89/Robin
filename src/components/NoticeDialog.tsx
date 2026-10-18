import { useState } from "react";
import { openLogFile } from "../lib/api";
import { useSession } from "../lib/session";

/**
 * 异常弹窗。
 *
 * 为什么需要它：纪要生成失败时页面上只有一行小字，用户切个页面、或者视线没落上去，
 * 结果就是「跑完了但什么都没生成，也没有任何提示」。这里把它弹到眼前，
 * 并给出「详情已写入日志」的去处 —— 光说失败而不给排查手段，等于没说。
 *
 * 弹窗里只放**一句人话**（网络错误 / 无权限 / 找不到接口…），
 * 原始的 URL、状态码、响应体一律留在日志里；按钮直接打开那个日志文件。
 */
export default function NoticeDialog() {
  const session = useSession();
  const [revealing, setRevealing] = useState(false);
  const [revealError, setRevealError] = useState("");

  const notice = session.notice;
  if (!notice) return null;

  const isError = notice.kind === "error";

  async function openLogs() {
    setRevealError("");
    setRevealing(true);
    try {
      await openLogFile();
    } catch (err) {
      setRevealError(String(err));
    } finally {
      setRevealing(false);
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/40 p-6"
      role="dialog"
      aria-modal="true"
      onClick={session.dismissNotice}
    >
      <div
        className="w-full max-w-md rounded-2xl border border-slate-200 bg-white p-6 shadow-2xl"
        // 点内容区不该关掉弹窗，否则用户想选中报错文字时会被误关。
        onClick={(event) => event.stopPropagation()}
      >
        <div className="flex items-start gap-3">
          <span
            className={`mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-full ${
              isError ? "bg-red-50 text-red-600" : "bg-amber-50 text-amber-600"
            }`}
          >
            <svg
              width="17"
              height="17"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
            >
              <path d="M12 9v4m0 4h.01M10.3 3.9 1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z" />
            </svg>
          </span>
          <div className="min-w-0 flex-1">
            <h2 className="text-sm font-semibold text-slate-800">
              {notice.title}
            </h2>
            <p className="selectable mt-2 max-h-56 overflow-y-auto whitespace-pre-wrap break-words rounded-lg bg-slate-50 px-3 py-2 text-xs leading-relaxed text-slate-600">
              {notice.message}
            </p>
            <p className="mt-2 text-[11px] leading-relaxed text-slate-400">
              完整信息（请求地址、HTTP 状态码、响应内容、引擎输出）已写入日志文件。
            </p>
            {revealError && (
              <p className="selectable mt-2 text-[11px] text-red-600">
                打开日志文件失败：{revealError}
              </p>
            )}
          </div>
        </div>

        <div className="mt-5 flex justify-end gap-2">
          <button
            onClick={openLogs}
            disabled={revealing}
            className="rounded-lg border border-slate-200 px-3 py-2 text-xs text-slate-600 transition-colors hover:bg-slate-50 disabled:opacity-50"
          >
            {revealing ? "打开中…" : "打开日志文件"}
          </button>
          <button
            autoFocus
            onClick={session.dismissNotice}
            className="rounded-lg bg-indigo-600 px-4 py-2 text-xs font-medium text-white transition-colors hover:bg-indigo-700"
          >
            知道了
          </button>
        </div>
      </div>
    </div>
  );
}
