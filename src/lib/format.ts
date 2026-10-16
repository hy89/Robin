/** 秒 → `MM:SS`，超过一小时给 `H:MM:SS`。 */
export function formatDuration(totalSeconds: number): string {
  const total = Math.max(0, Math.floor(totalSeconds || 0));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  const pad = (value: number) => String(value).padStart(2, "0");
  return hours > 0
    ? `${hours}:${pad(minutes)}:${pad(seconds)}`
    : `${pad(minutes)}:${pad(seconds)}`;
}

const pad = (value: number) => String(value).padStart(2, "0");

/**
 * 耗时（秒）→ `21.1 秒`；超过一分钟给 `1 分 05 秒`。
 *
 * 和后端导出件里的写法保持一致（`history::format_secs`），
 * 免得同一个数字在界面和导出文件里长得不一样。
 */
export function formatSeconds(seconds: number): string {
  const value = Math.max(0, seconds || 0);
  if (value < 60) return `${value.toFixed(1)} 秒`;
  const total = Math.round(value);
  return `${Math.floor(total / 60)} 分 ${pad(total % 60)} 秒`;
}

/** RFC3339 → `2026-10-13 17:32`；解析不了就原样返回。 */
export function formatDateTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** 侧栏用的紧凑时间：今天只给时刻，今年给月日，跨年才带年份。 */
export function formatMeetingTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  const now = new Date();
  const clock = `${pad(date.getHours())}:${pad(date.getMinutes())}`;
  if (date.toDateString() === now.toDateString()) return `今天 ${clock}`;
  const monthDay = `${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  if (date.getFullYear() === now.getFullYear()) return `${monthDay} ${clock}`;
  return `${date.getFullYear()}-${monthDay}`;
}
