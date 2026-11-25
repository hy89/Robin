import { useEffect, useState } from "react";
import { useSession } from "../lib/session";

/**
 * 窗口内右下角的「处理完成」浮层。
 *
 * 为什么还要这个：系统通知受 Windows 的勿扰模式、按应用的「横幅」开关影响，
 * 常见情况是只进通知中心、不弹出来。用户在窗口里等结果时，这一层不依赖任何系统设置。
 */
export default function DoneToast() {
  const { doneAt } = useSession();
  const [visible, setVisible] = useState(false);

  useEffect(() => {
    if (!doneAt) return;
    setVisible(true);
    const timer = window.setTimeout(() => setVisible(false), 4000);
    return () => window.clearTimeout(timer);
  }, [doneAt]);

  if (!visible) return null;

  return (
    <div className="pointer-events-none fixed bottom-6 right-6 z-40 transition-all">
      <div className="flex items-center gap-2 rounded-xl border border-emerald-200 bg-white px-4 py-3 shadow-lg">
        <span className="flex h-5 w-5 items-center justify-center rounded-full bg-emerald-500 text-[11px] text-white">
          ✓
        </span>
        <span className="text-sm text-slate-700">处理完成</span>
      </div>
    </div>
  );
}
