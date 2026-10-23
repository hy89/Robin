/**
 * 转写结果的展示文案。
 *
 * 引擎固定是 SenseVoice int8 / CPU，界面上不再显示后端与设备信息 ——
 * 只有一个选项时，写出来只是噪音。
 */

/** 转写 + 纪要的总耗时。两者是先后跑的，所以直接相加。 */
export function totalSecs(
  transcribeSecs: number | null | undefined,
  summarySecs: number | null | undefined,
): number | null {
  if (transcribeSecs == null && summarySecs == null) return null;
  return (transcribeSecs ?? 0) + (summarySecs ?? 0);
}
