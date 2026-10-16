import { getCurrentWindow } from "@tauri-apps/api/window";
import Logo from "./Logo";

const appWindow = getCurrentWindow();

/** 自定义标题栏（窗口已设为无边框，decorations: false）。 */
export default function TitleBar() {
  return (
    <header
      data-tauri-drag-region
      className="flex h-11 shrink-0 items-center justify-between border-b border-slate-200 bg-white"
    >
      <div
        data-tauri-drag-region
        className="flex h-full items-center gap-2 pl-4"
      >
        <Logo size={18} />
        <span className="text-sm font-semibold tracking-wide text-slate-700">
          知更鸟
        </span>
      </div>

      <div className="flex h-full">
        <button
          onClick={() => appWindow.minimize()}
          title="最小化"
          className="flex h-full w-12 items-center justify-center text-slate-500 transition-colors hover:bg-slate-100"
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <rect y="4.5" width="10" height="1" fill="currentColor" />
          </svg>
        </button>
        <button
          onClick={() => appWindow.toggleMaximize()}
          title="最大化"
          className="flex h-full w-12 items-center justify-center text-slate-500 transition-colors hover:bg-slate-100"
        >
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none">
            <rect
              x="0.5"
              y="0.5"
              width="9"
              height="9"
              stroke="currentColor"
            />
          </svg>
        </button>
        <button
          onClick={() => appWindow.close()}
          title="关闭"
          className="flex h-full w-12 items-center justify-center text-slate-500 transition-colors hover:bg-red-500 hover:text-white"
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <path
              d="M0 0l10 10M10 0L0 10"
              stroke="currentColor"
              strokeWidth="1.1"
            />
          </svg>
        </button>
      </div>
    </header>
  );
}
