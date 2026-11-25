import { useState } from "react";
import TitleBar from "./components/TitleBar";
import Sidebar from "./components/Sidebar";
import RecordView from "./components/RecordView";
import SettingsView from "./components/SettingsView";
import MeetingDetailView from "./components/MeetingDetailView";
import DoneToast from "./components/DoneToast";
import NoticeDialog from "./components/NoticeDialog";
import TranscribeOptionsDialog from "./components/TranscribeOptionsDialog";
import { SessionProvider, useSession } from "./lib/session";

/**
 * 顶层视图。
 *
 * 刻意只有三个：录音与转写、某场会议的详情、设置。
 * 转写文本和会议纪要不是独立视图 —— 它们属于**某一场会议**，放在详情页里，
 * 这样「刚录完」和「三个月前那场」看到的是同一套界面，不用维护两条数据来源。
 */
export type View = "record" | "settings" | "meeting";

/**
 * 视图外壳。
 *
 * 注意 `SessionProvider` 包在 `Shell` 外面：录音/转写任务属于 Provider，
 * 不属于任何一个页面，所以切换视图不会打断任务。
 */
function Shell() {
  const [view, setView] = useState<View>("record");
  const [selectedMeeting, setSelectedMeeting] = useState<string | null>(null);
  const session = useSession();

  function openMeeting(directory: string) {
    setSelectedMeeting(directory);
    setView("meeting");
  }

  return (
    <div className="flex h-full flex-col bg-slate-50 text-slate-800">
      <TitleBar />
      <div className="flex min-h-0 flex-1">
        <Sidebar
          view={view}
          selectedMeeting={view === "meeting" ? selectedMeeting : null}
          onNewRecording={() => setView("record")}
          onOpenSettings={() => setView("settings")}
          onSelectMeeting={openMeeting}
        />
        <main className="min-w-0 flex-1 overflow-hidden">
          {view === "record" && (
            <RecordView
              onOpenSettings={() => setView("settings")}
              onOpenMeeting={openMeeting}
            />
          )}
          {view === "settings" && <SettingsView />}
          {view === "meeting" && selectedMeeting && (
            <MeetingDetailView
              directory={selectedMeeting}
              onRenamed={session.refreshHistory}
              onClosed={() => {
                session.refreshHistory();
                setSelectedMeeting(null);
                setView("record");
              }}
            />
          )}
        </main>
      </div>
      {/* 异常弹窗挂在最外层：无论当前在哪个视图，失败都要能弹到用户眼前。 */}
      <NoticeDialog />
      {/* 处理完成的窗口内提示：系统通知被勿扰/横幅设置挡住时兜底 */}
      <DoneToast />
      {/* 录音停止 / 导入 / 重新转写都要先选「是否区分说话人 + 人数」 */}
      <TranscribeOptionsDialog />
    </div>
  );
}

export default function App() {
  return (
    <SessionProvider>
      <Shell />
    </SessionProvider>
  );
}
