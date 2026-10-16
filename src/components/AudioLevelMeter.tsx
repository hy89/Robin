interface Props {
  /** 0.0 ~ 1.0 */
  rms: number;
  /** 0.0 ~ 1.0 */
  peak: number;
  /** 是否正在收音（暂停或空闲时置灰）。 */
  active: boolean;
  /** 左侧标签，例如「麦克风」「电脑声音」。 */
  label?: string;
  className?: string;
}

/** 对数刻度：把 0~1 映射到 0~100%，低音量也能看出变化。 */
function toPercent(value: number): number {
  const clamped = Math.min(1, Math.max(0, value));
  return Math.round(Math.log10(clamped * 9 + 1) * 100);
}

function barColor(percent: number): string {
  if (percent < 30) return "bg-emerald-500";
  if (percent < 70) return "bg-amber-500";
  return "bg-red-500";
}

/** 实时电平条：RMS 主条 + 峰值细线。 */
export default function AudioLevelMeter({
  rms,
  peak,
  active,
  label,
  className = "",
}: Props) {
  const rmsPercent = active ? toPercent(rms) : 0;
  const peakPercent = active ? toPercent(peak) : 0;

  return (
    <div className={`flex items-center gap-3 ${className}`}>
      <span
        className={`h-2 w-2 shrink-0 rounded-full ${
          active ? "bg-red-500 animate-pulse" : "bg-slate-300"
        }`}
      />

      {label && (
        <span className="w-16 shrink-0 text-xs text-slate-500">{label}</span>
      )}

      <div className="relative h-2.5 flex-1 overflow-hidden rounded-full bg-slate-200">
        <div
          className={`h-full rounded-full transition-[width] duration-100 ease-out ${barColor(
            rmsPercent,
          )}`}
          style={{ width: `${rmsPercent}%` }}
        />
        {peakPercent > rmsPercent && (
          <div
            className={`absolute inset-y-0 w-0.5 ${barColor(peakPercent)}`}
            style={{ left: `${Math.min(peakPercent, 99)}%` }}
          />
        )}
      </div>

      <span className="w-9 shrink-0 text-right font-mono text-xs text-slate-500">
        {rmsPercent}%
      </span>
    </div>
  );
}
