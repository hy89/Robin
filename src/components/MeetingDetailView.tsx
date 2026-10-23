import { useCallback, useEffect, useState } from "react";
import { confirm, save } from "@tauri-apps/plugin-dialog";
import {
  deleteMeeting,
  exportMeeting,
  getMeeting,
  listSummaryVersions,
  renameMeeting,
  revealMeetingFolder,
  transcriptText,
} from "../lib/api";
import { totalSecs } from "../lib/asr";
import { formatDateTime, formatDuration, formatSeconds } from "../lib/format";
import { useSession } from "../lib/session";
import type { MeetingDetail } from "../lib/types";
import SummaryVersionsDialog from "./SummaryVersionsDialog";
import TranscriptSegments from "./TranscriptSegments";

interface Props {
  /** 会议目录，同时是这场会议的标识。 */
  directory: string;
  /** 删除完成（或目录已不存在）后回到录音页。 */
  onClosed: () => void;
  /** 改了标题，外层需要刷新侧栏。 */
  onRenamed: () => void;
}

type Tab = "transcript" | "summary";
type Busy = "" | "rename" | "delete" | "export";

/** 标题里 Windows 不允许的字符换成空格，避免保存对话框里出现非法默认名。 */
function safeFileName(title: string): string {
  const cleaned = title
    .replace(/[<>:"/\\|?*\u0000-\u001f]/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/[. ]+$/, "");
  return cleaned || "会议";
}

export default function MeetingDetailView({
  directory,
  onClosed,
  onRenamed,
}: Props) {
  const session = useSession();
  const [detail, setDetail] = useState<MeetingDetail | null>(null);
  const [error, setError] = useState("");
  /** 中性提示（例如「已中断」）。用红色错误样式说「你点了停止」是不对的。 */
  const [hint, setHint] = useState("");
  const [tab, setTab] = useState<Tab>("transcript");
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState<Busy>("");
  /** 刚复制的是哪一块 —— 转写和纪要各有一个复制按钮，别互相串。 */
  const [copied, setCopied] = useState<"" | "transcript" | "summary">("");
  /** 历史版本数量：有归档才显示入口，避免空按钮占位。 */
  const [versionCount, setVersionCount] = useState(0);
  const [showVersions, setShowVersions] = useState(false);

  const load = useCallback(async () => {
    setError("");
    try {
      setDetail(await getMeeting(directory));
    } catch (err) {
      setDetail(null);
      setError(String(err));
    }
  }, [directory]);

  useEffect(() => {
    setEditing(false);
    setTab("transcript");
    load();
  }, [load]);

  // 任务在后台完成（用户可能切走过再回来）→ 重新读一次磁盘，
  // 否则页面还停着旧纪要。`historyVersion` 也会在别的会议完成时变，重读很便宜。
  useEffect(() => {
    if (session.historyVersion === 0) return;
    load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [session.historyVersion]);

  // 版本数量随「重新生成 / 删除版本」变化；内容变了也重拉一次最省心。
  useEffect(() => {
    listSummaryVersions(directory)
      .then((versions) => setVersionCount(versions.length))
      .catch(() => setVersionCount(0));
  }, [directory, session.historyVersion, detail?.summary_markdown]);

  // 用户点了「停止」：任务结束时不报错，给一句中性提示。
  useEffect(() => {
    const finished = session.finishedTask;
    if (!finished || finished.directory !== directory || !finished.cancelled) return;
    setHint(
      finished.kind === "summary"
        ? "已中断：本次没有生成纪要，原有内容未改动"
        : "已中断：本次没有重新转写，原有内容未改动",
    );
  }, [session.finishedTask, directory]);

  async function saveTitle() {
    if (!detail) return;
    const title = draft.trim();
    if (!title || title === detail.title) {
      setEditing(false);
      return;
    }
    setBusy("rename");
    try {
      await renameMeeting(directory, title);
      setDetail({ ...detail, title });
      setEditing(false);
      onRenamed();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  async function reveal() {
    try {
      await revealMeetingFolder(directory);
    } catch (err) {
      setError(String(err));
    }
  }

  async function remove() {
    if (!detail) return;
    const confirmed = await confirm(
      `「${detail.title}」的录音、转写和纪要都会从磁盘上删掉，无法恢复。`,
      {
        title: "删除会议",
        kind: "warning",
        okLabel: "删除",
        cancelLabel: "取消",
      },
    );
    if (!confirmed) return;
    setBusy("delete");
    try {
      await deleteMeeting(directory);
      onClosed();
    } catch (err) {
      setError(String(err));
      setBusy("");
    }
  }

  async function retranscribe() {
    if (!detail) return;
    setError("");
    setHint("");
    // 任务登记在 Session 里：切页不会丢，失败也会由它统一弹窗。
    await session.retranscribeMeeting(directory, detail.title);
  }

  async function summarize() {
    if (!detail) return;
    setError("");
    setHint("");
    await session.summarizeMeeting(directory, detail.title);
  }

  /** 中断正在跑的转写 / 纪要。 */
  async function cancelRunning() {
    await session.cancelDetailTask();
  }

  async function copyTranscript() {
    if (!detail) return;
    // 后端统一格式：`[00:01:12] 说话人 1：正文`，没分离时省略说话人。
    // 后端读盘失败（目录被移走）就退回内存里的纯文本，至少能复制出去。
    const text = await transcriptText(directory).catch(() => detail.transcript_text);
    await navigator.clipboard.writeText(text);
    setCopied("transcript");
    setTimeout(() => setCopied(""), 1500);
  }

  /** 复制纪要正文。粘到飞书 / 钉钉 / 邮件里是高频操作，别让人手动框选。 */
  async function copySummary() {
    if (!detail) return;
    await navigator.clipboard.writeText(detail.summary_markdown);
    setCopied("summary");
    setTimeout(() => setCopied(""), 1500);
  }

  /** 导出格式菜单的显隐。刻意做成显式选择而不是靠保存对话框的过滤器 ——
      对话框里切过滤器和改后缀是两步，容易导出一个后缀和内容不一致的文件。 */
  const [showExportMenu, setShowExportMenu] = useState(false);
  async function pickExport(format: "md" | "docx") {
    if (!detail) return;
    setShowExportMenu(false);
    const target = await save({
      title: "导出会议记录",
      defaultPath: `${safeFileName(detail.title)}.${format}`,
      filters: [
        {
          name: format === "docx" ? "Word 文档" : "Markdown",
          extensions: [format],
        },
      ],
    });
    if (!target) return;
    setBusy("export");
    setError("");
    try {
      await exportMeeting(directory, target);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy("");
    }
  }

  if (!detail) {
    return (
      <div className="flex h-full flex-col items-center justify-center gap-3 p-10 text-sm text-slate-400">
        {error ? (
          <>
            <p className="selectable text-red-600">{error}</p>
            <button
              onClick={onClosed}
              className="rounded-lg border border-slate-300 px-4 py-2 text-slate-600 transition-colors hover:bg-slate-50"
            >
              返回
            </button>
          </>
        ) : (
          "加载中…"
        )}
      </div>
    );
  }

  // 转写和生成纪要都是「要等很久、又给不出百分比」的动作，必须在界面上说得足够显眼 ——
  // 之前只在 tab 后面挂一行小字，用户会以为卡死了。这里给它一个盖住内容区的遮罩。
  /** 这场会议正在跑的任务；别的会议在跑时这里为 null，但按钮同样要禁用。 */
  const activeTask = session.detailTask?.directory === directory ? session.detailTask : null;
  const taskBusy = session.detailTask != null;

  const running = activeTask
    ? activeTask.kind === "transcribe"
      ? {
          title: activeTask.stage === "diarize" ? "正在区分说话人" : "正在转写",
          detail:
            activeTask.stage === "diarize"
              ? "正在按声纹把每段归到具体的人，长录音可能要一分钟。可以切到别的页面，任务不会中断。"
              : "本地识别中，长录音可能要几分钟。可以切到别的页面，任务不会中断。",
          percent: null as number | null,
        }
      : {
          title: "正在生成会议纪要",
          detail: activeTask.progress
            ? `${activeTask.progress.stage}${
                activeTask.progress.total > 1
                  ? ` ${activeTask.progress.current}/${activeTask.progress.total}`
                  : ""
              } · 正在调用大模型`
            : "正在调用大模型整理要点，请稍候",
          percent:
            activeTask.progress && activeTask.progress.total > 1
              ? (activeTask.progress.current / activeTask.progress.total) * 100
              : null,
        }
    : null;

  // 删除 / 改名 / 导出都是秒级操作，不值得为它们盖一层遮罩。
  const actionLabel =
    busy === "delete"
      ? "正在删除…"
      : busy === "rename"
        ? "正在保存…"
        : busy === "export"
          ? "正在导出…"
          : "";

  const elapsedParts: string[] = [];
  if (detail.transcribe_secs != null) {
    elapsedParts.push(`转写 ${formatSeconds(detail.transcribe_secs)}`);
  }
  if (detail.summary_secs != null) {
    elapsedParts.push(`纪要 ${formatSeconds(detail.summary_secs)}`);
  }
  const elapsedTotal = totalSecs(detail.transcribe_secs, detail.summary_secs);
  // 只有一项时「合计」等于它自己，写出来只是噪音。
  if (elapsedParts.length > 1 && elapsedTotal != null) {
    elapsedParts.push(`合计 ${formatSeconds(elapsedTotal)}`);
  }

  return (
    <div className="flex h-full flex-col">
      <div className="border-b border-slate-200 bg-white px-6 py-3">
        <div className="flex items-start justify-between gap-4">
          <div className="min-w-0 flex-1">
            {editing ? (
              <div className="flex items-center gap-2">
                <input
                  autoFocus
                  value={draft}
                  onChange={(event) => setDraft(event.target.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter") saveTitle();
                    if (event.key === "Escape") setEditing(false);
                  }}
                  className="min-w-0 flex-1 rounded-lg border border-slate-200 px-3 py-1.5 text-sm font-semibold outline-none focus:border-indigo-400"
                />
                <button
                  onClick={saveTitle}
                  disabled={busy === "rename"}
                  className="shrink-0 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white transition-colors hover:bg-indigo-700 disabled:bg-slate-300"
                >
                  保存
                </button>
                <button
                  onClick={() => setEditing(false)}
                  className="shrink-0 rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 transition-colors hover:bg-slate-50"
                >
                  取消
                </button>
              </div>
            ) : (
              <button
                onClick={() => {
                  setDraft(detail.title);
                  setEditing(true);
                }}
                title="点击改名"
                className="group flex max-w-full items-center gap-2 text-left"
              >
                <h1 className="truncate text-sm font-semibold text-slate-800">
                  {detail.title}
                </h1>
                <span
                  title="改名"
                  className="shrink-0 rounded-md border border-slate-200 p-1 text-slate-400 transition-colors group-hover:border-indigo-200 group-hover:bg-indigo-50 group-hover:text-indigo-600"
                >
                  <svg
                    width="13"
                    height="13"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  >
                    <path d="M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z" />
                  </svg>
                </span>
              </button>
            )}
            <p className="mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-slate-400">
              <span
                className={`rounded px-1 text-[10px] ${
                  detail.source_audio
                    ? "bg-sky-50 text-sky-600"
                    : "bg-slate-100 text-slate-500"
                }`}
              >
                {detail.source_audio ? "导入" : "录音"}
              </span>
              <span>{formatDateTime(detail.created_at)}</span>
              <span className="text-slate-300">·</span>
              <span>时长 {formatDuration(detail.duration_secs)}</span>
              {elapsedParts.length > 0 && (
                <>
                  <span className="text-slate-300">·</span>
                  <span>{elapsedParts.join(" · ")}</span>
                </>
              )}
            </p>
          </div>

          <div className="flex shrink-0 gap-2">
            <div className="relative">
              <button
                onClick={() => setShowExportMenu((open) => !open)}
                disabled={busy === "export"}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 transition-colors hover:bg-slate-50 disabled:opacity-50"
              >
                {busy === "export" ? "导出中…" : "导出"}
              </button>
              {showExportMenu && (
                <>
                  {/* 透明背板：点菜单外面就当取消 */}
                  <div
                    className="fixed inset-0 z-10"
                    onClick={() => setShowExportMenu(false)}
                  />
                  <div className="absolute right-0 top-full z-20 mt-1 w-44 overflow-hidden rounded-lg border border-slate-200 bg-white py-1 shadow-lg">
                    <button
                      onClick={() => pickExport("md")}
                      className="block w-full px-3 py-1.5 text-left text-xs text-slate-600 transition-colors hover:bg-slate-50"
                    >
                      Markdown（.md）
                    </button>
                    <button
                      onClick={() => pickExport("docx")}
                      className="block w-full px-3 py-1.5 text-left text-xs text-slate-600 transition-colors hover:bg-slate-50"
                    >
                      Word 文档（.docx）
                    </button>
                  </div>
                </>
              )}
            </div>
            <button
              onClick={reveal}
              className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 transition-colors hover:bg-slate-50"
            >
              打开文件夹
            </button>
            <button
              onClick={remove}
              disabled={busy === "delete"}
              className="rounded-lg border border-red-200 px-3 py-1.5 text-xs text-red-600 transition-colors hover:bg-red-50 disabled:opacity-50"
            >
              删除
            </button>
          </div>
        </div>

        <div className="mt-3 flex items-center gap-1">
          <TabButton active={tab === "transcript"} onClick={() => setTab("transcript")}>
            转写文本
          </TabButton>
          <TabButton active={tab === "summary"} onClick={() => setTab("summary")}>
            会议纪要
          </TabButton>
          {actionLabel && (
            <span className="ml-2 text-xs text-slate-400">{actionLabel}</span>
          )}

          <div className="ml-auto flex gap-2">
            {tab === "transcript" && detail.segments.length > 0 && (
              <button
                onClick={copyTranscript}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 transition-colors hover:bg-slate-50"
              >
                {copied === "transcript" ? "已复制" : "复制全文"}
              </button>
            )}
            {tab === "summary" && detail.summary_markdown.trim() && (
              <button
                onClick={copySummary}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 transition-colors hover:bg-slate-50"
              >
                {copied === "summary" ? "已复制" : "复制纪要"}
              </button>
            )}
            {tab === "summary" && versionCount > 0 && (
              <button
                onClick={() => setShowVersions(true)}
                className="rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 transition-colors hover:bg-slate-50"
              >
                历史版本 {versionCount}
              </button>
            )}
            {tab === "transcript" ? (
              <button
                onClick={retranscribe}
                disabled={taskBusy}
                title={taskBusy && activeTask?.kind !== "transcribe" ? "另一场会议的任务正在执行" : undefined}
                className="flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white transition-colors hover:bg-indigo-700 disabled:cursor-not-allowed disabled:bg-slate-300"
              >
                {activeTask?.kind === "transcribe" && <Spinner />}
                {activeTask?.kind === "transcribe" ? "转写中…" : "重新转写"}
              </button>
            ) : (
              <button
                onClick={summarize}
                disabled={taskBusy || detail.segments.length === 0}
                title={
                  detail.segments.length === 0
                    ? detail.transcribed
                      ? "这段录音没有识别到文字，无法生成纪要"
                      : "先转写才能生成纪要"
                    : undefined
                }
                className="flex items-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-medium text-white transition-colors hover:bg-indigo-700 disabled:cursor-not-allowed disabled:bg-slate-300"
              >
                {activeTask?.kind === "summary" && <Spinner />}
                {activeTask?.kind === "summary"
                  ? "生成中…"
                  : detail.summary_markdown.trim()
                    ? "重新生成"
                    : "生成纪要"}
              </button>
            )}
          </div>
        </div>
      </div>

      {error && (
        <p className="selectable border-b border-red-100 bg-red-50 px-6 py-2 text-xs text-red-600">
          {error}
        </p>
      )}

      {hint && (
        <p className="border-b border-amber-100 bg-amber-50 px-6 py-2 text-xs text-amber-700">
          {hint}
        </p>
      )}

      <div className="relative min-h-0 flex-1">
        <div className="h-full overflow-y-auto p-6">
          {tab === "transcript" ? (
            detail.segments.length > 0 ? (
              <TranscriptSegments segments={detail.segments} />
            ) : detail.transcribed ? (
              // 转写跑完了但一个字都没识别出来 —— 和「还没转写」是两件事，
              // 混成一句会让用户以为转写根本没执行。
              <EmptyState
                text="这段录音没有识别到文字"
                hint="转写已经执行完了，只是没有识别出任何内容。可能是录音里没有语音，或音量太低。"
                actionLabel="重新转写"
                onAction={retranscribe}
                disabled={taskBusy}
              />
            ) : (
              <EmptyState
                text="这场会议还没有转写结果"
                actionLabel="重新转写"
                onAction={retranscribe}
                disabled={taskBusy}
              />
            )
          ) : detail.summary_markdown.trim() ? (
            <div className="mx-auto max-w-3xl">
              <pre className="selectable whitespace-pre-wrap rounded-xl border border-slate-200 bg-white p-5 text-sm leading-relaxed text-slate-700">
                {detail.summary_markdown}
              </pre>
            </div>
          ) : (
            <EmptyState
              text="这场会议还没有生成纪要"
              hint="会调用你在「设置」里配置的大模型端点，把转写整理成结论 / 待办 / 待确认"
              actionLabel="生成纪要"
              onAction={summarize}
              disabled={taskBusy || detail.segments.length === 0}
              disabledHint="先转写才能生成纪要"
            />
          )}
        </div>

        {showVersions && detail && (
          <SummaryVersionsDialog
            directory={directory}
            title={detail.title}
            currentSummary={detail.summary_markdown}
            onClose={() => setShowVersions(false)}
            onChanged={async () => {
              await load();
            }}
          />
        )}

        {/* 生成中：盖住内容区，说清楚「在做什么、还要多久」 */}
        {running && (
          <div className="absolute inset-0 z-10 flex items-center justify-center bg-white/70 backdrop-blur-[2px]">
            <div className="flex w-80 flex-col items-center gap-4 rounded-2xl border border-indigo-100 bg-white px-8 py-7 shadow-xl">
              <span className="h-10 w-10 animate-spin rounded-full border-[3px] border-indigo-200 border-t-indigo-600" />
              <div className="text-center">
                <p className="text-sm font-semibold text-slate-800">
                  {running.title}
                </p>
                <p className="mt-1.5 text-xs leading-relaxed text-slate-500">
                  {running.detail}
                </p>
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-slate-100">
                {running.percent != null ? (
                  <div
                    className="h-full rounded-full bg-indigo-500 transition-all duration-300"
                    style={{
                      width: `${Math.min(100, Math.max(4, running.percent))}%`,
                    }}
                  />
                ) : (
                  // 转写拿不到百分比，用一段来回跑的条表示「还在动」
                  <div className="h-full w-1/3 animate-pulse rounded-full bg-indigo-400" />
                )}
              </div>
              {/* 转写可能几分钟、纪要可能几十秒，用户得能反悔。 */}
              <button
                onClick={cancelRunning}
                className="rounded-lg border border-slate-300 px-4 py-1.5 text-xs text-slate-600 transition-colors hover:border-red-200 hover:bg-red-50 hover:text-red-600"
              >
                停止
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

/** 按钮里的小号转圈图标。 */
function Spinner() {
  return (
    <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-white/40 border-t-white" />
  );
}

function TabButton({
  active,
  onClick,
  children,
}: {
  active: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      onClick={onClick}
      className={`rounded-lg px-3 py-1.5 text-xs transition-colors ${
        active
          ? "bg-indigo-50 font-medium text-indigo-600"
          : "text-slate-500 hover:bg-slate-100"
      }`}
    >
      {children}
    </button>
  );
}

function EmptyState({
  text,
  hint,
  actionLabel,
  onAction,
  disabled,
  disabledHint,
}: {
  text: string;
  hint?: string;
  actionLabel: string;
  onAction: () => void;
  disabled?: boolean;
  disabledHint?: string;
}) {
  return (
    <div className="flex flex-col items-center gap-3 rounded-xl border border-dashed border-slate-200 py-16 text-sm text-slate-400">
      <p>{text}</p>
      {hint && <p className="max-w-sm text-center text-xs">{hint}</p>}
      <button
        onClick={onAction}
        disabled={disabled}
        className="rounded-lg border border-slate-300 px-4 py-2 text-xs text-slate-600 transition-colors hover:bg-slate-50 disabled:cursor-not-allowed disabled:opacity-50"
      >
        {actionLabel}
      </button>
      {disabled && disabledHint && (
        <p className="text-xs text-amber-500">{disabledHint}</p>
      )}
    </div>
  );
}
