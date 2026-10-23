import type { TranscriptSegment } from "../lib/types";

/** 时间区间 `00:00:01.000 --> 00:00:03.000` 只取起点做时间轴。 */
function startTime(range: string): string {
  return range.split("-->")[0]?.trim() ?? range;
}

/** 转写分段列表；转写页与会议详情页共用。 */
export default function TranscriptSegments({
  segments,
}: {
  segments: TranscriptSegment[];
}) {
  return (
    <div className="mx-auto max-w-3xl space-y-3">
      {segments.map((segment, position) => (
        <div
          key={`${segment.index}-${position}`}
          className="flex gap-4 rounded-xl border border-slate-200 bg-white px-4 py-3"
        >
          <span className="shrink-0 pt-0.5 font-mono text-xs text-slate-400">
            {startTime(segment.range)}
          </span>
          {segment.speaker != null && (
            <span className="h-fit shrink-0 rounded bg-indigo-50 px-1.5 py-0.5 text-[10px] text-indigo-600">
              说话人 {segment.speaker}
            </span>
          )}
          <p className="selectable text-sm leading-relaxed text-slate-700">
            {segment.text}
          </p>
        </div>
      ))}
    </div>
  );
}
