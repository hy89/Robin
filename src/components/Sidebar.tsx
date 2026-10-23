import { useEffect, useState } from "react";
import type { View } from "../App";
import { listMeetings } from "../lib/api";
import { formatDuration, formatMeetingTime, formatSeconds } from "../lib/format";
import { useSession, type JobPhase } from "../lib/session";
import type { MeetingSummary } from "../lib/types";

interface Props {
  view: View;
  /** 当前打开的会议目录。 */
  selectedMeeting: string | null;
  onNewRecording: () => void;
  onOpenSettings: () => void;
  onSelectMeeting: (directory: string) => void;
}

const PHASE_LABEL: Record<Exclude<JobPhase, "idle">, string> = {
  recording: "录音中",
  paused: "已暂停",
  saving: "保存录音中",
  transcribing: "转写中",
  summarizing: "生成纪要中",
  done: "转写完成",
  cancelled: "已中断",
  error: "出错了",
};

/** 侧栏任务状态条：切页后依然能看到任务进度。 */
function JobStatus({ onOpenMeeting }: { onOpenMeeting: (directory: string) => void }) {
  const session = useSession();
  if (session.phase === "idle") return null;

  const isLive = session.phase === "recording" || session.phase === "paused";
  const isError = session.phase === "error";
  const isDone = session.phase === "done";
  const isCancelled = session.phase === "cancelled";
  const directory = session.meetingDirectory;

  const tone = isError
    ? { box: "bg-red-50", text: "text-red-700" }
    : isDone
      ? { box: "bg-emerald-50", text: "text-emerald-700" }
      : isCancelled
        ? { box: "bg-amber-50", text: "text-amber-700" }
        : { box: "bg-indigo-50", text: "text-indigo-700" };

  const content = (
    <>
      <div className="flex items-center gap-2">
        {isLive ? (
          <span
            className={`h-2 w-2 shrink-0 rounded-full ${
              session.phase === "paused"
                ? "bg-amber-500"
                : "animate-pulse bg-red-500"
            }`}
          />
        ) : isDone ? (
          <svg
            width="14"
            height="14"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.6"
            strokeLinecap="round"
            strokeLinejoin="round"
            className="shrink-0 text-emerald-600"
          >
            <path d="m5 13 4 4L19 7" />
          </svg>
        ) : isError ? (
          <span className="h-2 w-2 shrink-0 rounded-full bg-red-500" />
        ) : isCancelled ? (
          <svg
            width="14"
            height="14"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="2.4"
            strokeLinecap="round"
            strokeLinejoin="round"
            className="shrink-0 text-amber-600"
          >
            <path d="M7 7h10v10H7z" />
          </svg>
        ) : (
          <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-indigo-200 border-t-indigo-600" />
        )}
        <span className={`truncate text-xs ${tone.text}`}>
          {PHASE_LABEL[session.phase]}
        </span>
        {isLive && (
          <span className="ml-auto shrink-0 font-mono text-xs text-indigo-600">
            {formatDuration(session.durationSecs)}
          </span>
        )}
      </div>
      {(isDone || isCancelled) && (
        <span
          className={`mt-0.5 block text-[11px] ${
            isCancelled ? "text-amber-600/80" : "text-emerald-600/80"
          }`}
        >
          {isDone && session.totalSecs != null
            ? `耗时 ${formatSeconds(session.totalSecs)} · `
            : ""}
          {directory ? "点击查看结果" : "已完成"}
        </span>
      )}
    </>
  );

  const className = `w-full rounded-lg px-3 py-2 text-left ${tone.box}`;
  if ((isDone || isCancelled) && directory) {
    return (
      <div className="mx-2 mb-2">
        <button
          onClick={() => onOpenMeeting(directory)}
          className={`${className} transition-opacity hover:opacity-80`}
        >
          {content}
        </button>
      </div>
    );
  }
  return <div className={`mx-2 mb-2 rounded-lg px-3 py-2 ${tone.box}`}>{content}</div>;
}

/**
 * 详情页发起的任务（重新转写 / 生成纪要）。
 *
 * 和 `JobStatus` 分开：那个只反映「录音 → 转写 → 纪要」流水线，任务状态在
 * Session 的 `phase` 里；这个是用户从会议详情页手动点出来的，任务本身还在后端跑。
 * 切到设置或录音页时，这是唯一能看见它、并且能回到那场会议的入口。
 */
function DetailJobStatus({ onOpenMeeting }: { onOpenMeeting: (directory: string) => void }) {
  const session = useSession();
  const task = session.detailTask;
  const finished = session.finishedTask;
  const [now, setNow] = useState(() => Date.now());

  // 只为了让「已运行 N 秒」往前走；任务结束就停掉，不空转。
  useEffect(() => {
    if (!task) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [task]);

  if (task) {
    const elapsed = Math.max(0, Math.floor((now - task.startedAt) / 1000));
    const action =
      task.kind === "summary"
        ? "生成纪要中"
        : task.stage === "diarize"
          ? "区分说话人中"
          : "重新转写中";
    const progress =
      task.progress && task.progress.total > 1
        ? ` · ${task.progress.current}/${task.progress.total}`
        : "";
    return (
      <div className="mx-2 mb-2">
        <button
          onClick={() => onOpenMeeting(task.directory)}
          className="w-full rounded-lg bg-indigo-50 px-3 py-2 text-left transition-opacity hover:opacity-80"
        >
          <div className="flex items-center gap-2">
            <span className="h-3 w-3 shrink-0 animate-spin rounded-full border-2 border-indigo-200 border-t-indigo-600" />
            <span className="truncate text-xs text-indigo-700">
              {action} · {task.title}
            </span>
            <span className="ml-auto shrink-0 font-mono text-xs text-indigo-600">
              {formatDuration(elapsed)}
              {progress}
            </span>
          </div>
          <span className="mt-0.5 block text-[11px] text-indigo-600/80">
            点击回到这场会议
          </span>
        </button>
      </div>
    );
  }

  if (!finished) return null;

  const failed = !finished.cancelled && Boolean(finished.error);
  const tone = failed
    ? { box: "bg-red-50", text: "text-red-700", note: "text-red-600/80" }
    : finished.cancelled
      ? { box: "bg-amber-50", text: "text-amber-700", note: "text-amber-600/80" }
      : { box: "bg-emerald-50", text: "text-emerald-700", note: "text-emerald-600/80" };
  const label = failed
    ? `${finished.kind === "summary" ? "生成纪要" : "重新转写"}失败`
    : finished.cancelled
      ? "已中断"
      : `${finished.kind === "summary" ? "纪要已生成" : "转写已完成"}`;

  return (
    <div className="mx-2 mb-2">
      <button
        onClick={() => onOpenMeeting(finished.directory)}
        className={`w-full rounded-lg px-3 py-2 text-left transition-opacity hover:opacity-80 ${tone.box}`}
      >
        <span className={`block truncate text-xs ${tone.text}`}>
          {label} · {finished.title}
        </span>
        <span className={`mt-0.5 block text-[11px] ${tone.note}`}>
          {finished.secs != null && !failed
            ? `耗时 ${formatSeconds(finished.secs)} · 点击查看`
            : "点击查看"}
        </span>
      </button>
    </div>
  );
}

/** 来源标签：这场会议是本应用录的，还是导入的外部音频。 */
function SourceTag({ imported }: { imported: boolean }) {
  return (
    <span
      className={`shrink-0 rounded px-1 text-[10px] ${
        imported
          ? "bg-sky-50 text-sky-600"
          : "bg-slate-100 text-slate-500"
      }`}
    >
      {imported ? "导入" : "录音"}
    </span>
  );
}

/** 会议历史列表：搜索框 + 时间倒序。 */
function MeetingList({
  selected,
  onSelect,
}: {
  selected: string | null;
  onSelect: (directory: string) => void;
}) {
  const { historyVersion } = useSession();
  const [query, setQuery] = useState("");
  const [debounced, setDebounced] = useState("");
  const [meetings, setMeetings] = useState<MeetingSummary[]>([]);
  const [error, setError] = useState("");

  // 输入即过滤，但别每个字符都打一次 IPC。
  useEffect(() => {
    const timer = setTimeout(() => setDebounced(query), 250);
    return () => clearTimeout(timer);
  }, [query]);

  // historyVersion 变了说明刚录完 / 导入了新会议，重新拉一次列表。
  useEffect(() => {
    let cancelled = false;
    listMeetings(debounced)
      .then((rows) => {
        if (cancelled) return;
        setMeetings(rows);
        setError("");
      })
      .catch((err) => {
        if (!cancelled) setError(String(err));
      });
    return () => {
      cancelled = true;
    };
  }, [debounced, historyVersion]);

  const searching = debounced.trim().length > 0;

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="px-3 pb-1">
        <input
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="搜索标题或内容"
          className="w-full rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs outline-none transition-colors focus:border-indigo-400"
        />
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-3 py-1">
        {error ? (
          <p className="selectable rounded-lg bg-red-50 px-2 py-1.5 text-[11px] text-red-600">
            读取失败：{error}
          </p>
        ) : meetings.length === 0 ? (
          <div className="rounded-lg border border-dashed border-slate-200 px-3 py-6 text-center text-xs text-slate-400">
            {searching ? "没有匹配的会议" : "暂无会议记录"}
          </div>
        ) : (
          <ul className="space-y-0.5">
            {meetings.map((meeting) => {
              const active = selected === meeting.directory;
              return (
                <li key={meeting.directory}>
                  <button
                    onClick={() => onSelect(meeting.directory)}
                    title={meeting.title}
                    className={[
                      "w-full rounded-lg px-2.5 py-2 text-left transition-colors",
                      active ? "bg-indigo-50" : "hover:bg-slate-100",
                    ].join(" ")}
                  >
                    <span className="flex items-center gap-1.5">
                      <span
                        className={`truncate text-xs ${
                          active ? "font-medium text-indigo-700" : "text-slate-700"
                        }`}
                      >
                        {meeting.title}
                      </span>
                      {meeting.has_summary && (
                        <span className="shrink-0 rounded bg-emerald-50 px-1 text-[10px] text-emerald-600">
                          纪要
                        </span>
                      )}
                    </span>
                    {/* 这一行里的每一项都别折行：一旦某个标签换行，条目的高度就跟
                        别的条目不一样了，列表看起来会参差不齐。 */}
                    <span className="mt-0.5 flex items-center gap-1 whitespace-nowrap text-[11px] text-slate-400">
                      <SourceTag imported={meeting.imported} />
                      <span>{formatMeetingTime(meeting.created_at)}</span>
                      {meeting.duration_secs > 0 && (
                        <>
                          <span className="text-slate-300">·</span>
                          <span className="shrink-0 font-mono">
                            {formatDuration(meeting.duration_secs)}
                          </span>
                        </>
                      )}
                      {/*
                        两种「没内容」必须分开说：
                        - 没转过 / 被中断 → 未转写（这件事还没做）
                        - 转过了但这段录音里没语音 → 未识别（做完了，只是没有文字）
                        混成一句会让用户以为转写根本没跑。
                        标签刻意取最短的「未识别」：侧栏这一行还要塞来源、时间、时长，
                        长一点就会换行，条目高度就不齐了。
                      */}
                      {!meeting.transcribed ? (
                        <>
                          <span className="text-slate-300">·</span>
                          <span className="shrink-0 whitespace-nowrap text-amber-500">
                            未转写
                          </span>
                        </>
                      ) : (
                        !meeting.has_transcript && (
                          <>
                            <span className="text-slate-300">·</span>
                            <span className="shrink-0 whitespace-nowrap text-slate-500">
                              未识别
                            </span>
                          </>
                        )
                      )}
                    </span>
                    {searching && meeting.excerpt && (
                      <span className="mt-1 line-clamp-2 block text-[11px] leading-snug text-slate-400">
                        {meeting.excerpt}
                      </span>
                    )}
                  </button>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </div>
  );
}

export default function Sidebar({
  view,
  selectedMeeting,
  onNewRecording,
  onOpenSettings,
  onSelectMeeting,
}: Props) {
  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-slate-200 bg-white">
      <div className="p-2">
        <button
          onClick={onNewRecording}
          className={[
            "flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition-colors",
            view === "record"
              ? "bg-indigo-50 font-medium text-indigo-600"
              : "text-slate-600 hover:bg-slate-100",
          ].join(" ")}
        >
          <svg
            width="16"
            height="16"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <path d="M12 3v12m0 0a3 3 0 0 0 3-3V6a3 3 0 0 0-6 0v6a3 3 0 0 0 3 3Zm-7-3a7 7 0 0 0 14 0M12 17v4" />
          </svg>
          录音与转写
        </button>
      </div>

      <div className="mx-3 my-1 border-t border-slate-100" />

      <div className="px-4 pb-1">
        <p className="text-xs font-medium text-slate-400">会议历史</p>
      </div>

      <MeetingList selected={selectedMeeting} onSelect={onSelectMeeting} />

      <JobStatus onOpenMeeting={onSelectMeeting} />
      <DetailJobStatus onOpenMeeting={onSelectMeeting} />

      <div className="border-t border-slate-200 p-2">
        <button
          onClick={onOpenSettings}
          className={[
            "flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm transition-colors",
            view === "settings"
              ? "bg-indigo-50 font-medium text-indigo-600"
              : "text-slate-600 hover:bg-slate-100",
          ].join(" ")}
        >
          <svg
            width="16"
            height="16"
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <circle cx="12" cy="12" r="3" />
            <path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-2.9 1.2V21a2 2 0 1 1-4 0v-.1A1.7 1.7 0 0 0 7 19.4a1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0-1.2-2.9H1a2 2 0 1 1 0-4h.1A1.7 1.7 0 0 0 2.6 7a1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.9.3H7a1.7 1.7 0 0 0 1-1.5V1a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.9V7a1.7 1.7 0 0 0 1.5 1H23a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z" />
          </svg>
          设置
        </button>
      </div>
    </aside>
  );
}
