/**
 * 转写结果的展示文案。
 *
 * 目前只有一个引擎（SenseVoice int8 / CPU），所以这里只负责把清单里记下的
 * 「后端 + 设备 + 耗时」渲染成人话；后端选择器已经不需要了。
 */

/**
 * 实际使用的后端 + 设备名 → 一行可读描述。
 *
 * 设备名比后端名更有信息量：`CPU` 是一回事，`CPU · Apple M3` 是另一回事。
 * CPU 后端没有设备名，就只显示后端。
 */
export function describeBackend(
  backend: string | null | undefined,
  device: string | null | undefined,
): string {
  if (!backend) return "—";
  return device ? `${backend} · ${device}` : backend;
}

/** 转写 + 纪要的总耗时。两者是先后跑的，所以直接相加。 */
export function totalSecs(
  transcribeSecs: number | null | undefined,
  summarySecs: number | null | undefined,
): number | null {
  if (transcribeSecs == null && summarySecs == null) return null;
  return (transcribeSecs ?? 0) + (summarySecs ?? 0);
}
