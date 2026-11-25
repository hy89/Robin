import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
} from "@tauri-apps/plugin-notification";
import * as api from "./api";
import { formatDuration } from "./format";
import type {
  AppConfig,
  AsrFinished,
  RecordingOptions,
  SummaryFinished,
} from "./types";

/**
 * 一次「录音 → 转写」任务所处的阶段。
 *
 * 任务状态刻意放在 App 根部（Provider）而不是某个页面组件里：
 * 之前放在 RecordView 内，一旦切页组件卸载，进行中的转写就没人接结果了。
 */
export type JobPhase =
  | "idle"
  | "recording"
  | "paused"
  | "saving"
  | "transcribing"
  | "summarizing"
  | "done"
  /** 用户主动点了「停止」。**不是出错**，界面上要说「已中断」而不是「失败」。 */
  | "cancelled"
  | "error";

/**
 * 长任务结束时的系统通知（右下角弹一条）。
 *
 * 用户会把窗口切走甚至最小化，页内提示根本看不见 —— 只有用系统通知才能把人叫回来。
 * 标题写应用名：Windows 的通知一般自带应用名，但绿色版（未走安装包）可能显示不出来，
 * 写在标题里保证「一眼知道是谁弹的」。内容只说「处理完成」，细节回界面看。
 */
async function notifyDone() {
  try {
    let granted = await isPermissionGranted();
    if (!granted) granted = (await requestPermission()) === "granted";
    if (granted) sendNotification({ title: "知更鸟", body: "处理完成" });
  } catch {
    // 通知发不出去就算了：它是锦上添花，不能影响主流程
  }
}

/** 最近一次转写实际跑在哪、跑了多久（来自后端的 `asr-finished`）。 */
export interface AsrRunState {
  /** 后端名：CPU / Vulkan / CUDA。 */
  backend: string;
  /** 设备名，如 `NVIDIA GeForce GTX 1060`；CPU 后端为 null。 */
  device: string | null;
  /** 转写耗时（秒）。 */
  secs: number;
}

/** 详情页手动发起的长任务。 */
export type DetailTaskKind = "transcribe" | "summary";

/**
 * 从会议详情页发起的后台任务（重新转写 / 生成纪要）。
 *
 * 它必须活在 Provider 里：详情页一切走就被卸载，任务却还在后端跑。
 * `Sidebar` 常驻，靠它显示「正在执行」并支持点击找回。
 */
export interface DetailTask {
  kind: DetailTaskKind;
  directory: string;
  title: string;
  /** 毫秒时间戳，前端算「已运行」用。 */
  startedAt: number;
  /** 纪要的分段进度；转写没有百分比，为 null。 */
  progress: { stage: string; current: number; total: number } | null;
  /** 转写任务的子阶段：`diarize` 表示正在区分说话人。 */
  stage?: "diarize" | null;
}

/** 转写前的选项弹窗：录音停止 / 导入 / 重新转写共用。 */
export type TranscribeKind = "recording" | "import" | "retranscribe";

export interface TranscribePrompt {
  kind: TranscribeKind;
  /** 录音与重新转写时有会议目录。 */
  directory?: string;
  title?: string;
  /** 导入时的源文件。 */
  file?: string;
}

export interface TranscribeOptions {
  diarize: boolean;
  /** 会议人数，1~20。 */
  speakers: number;
}

/** 刚结束的任务：侧栏留几秒，让不在详情页的用户知道跑完了。 */
export interface FinishedTask {
  kind: DetailTaskKind;
  directory: string;
  title: string;
  cancelled: boolean;
  error: string | null;
  secs: number | null;
}

/**
 * 需要**弹窗**告知用户的异常。
 *
 * 页面上那行小字太容易被错过 —— 用户切到别的页面、或者根本没往下看，
 * 结果就是「跑完了但什么都没生成，也没有任何提示」。纪要失败走这里弹出来。
 */
export interface Notice {
  kind: "error" | "warning";
  title: string;
  message: string;
}

export interface SessionValue {
  phase: JobPhase;
  /** 麦克风电平，0.0 ~ 1.0 */
  micRms: number;
  micPeak: number;
  /** 系统声音电平，0.0 ~ 1.0；未采集时为 0 */
  systemRms: number;
  systemPeak: number;
  /** 本次录音是否在采集系统声音。 */
  capturingSystem: boolean;
  durationSecs: number;
  /** 当前阶段的中文说明，可直接展示。 */
  statusText: string;
  /**
   * 本次任务对应的会议目录。
   *
   * 任务完成后界面靠它跳转到会议详情页 —— 转写结果与纪要都存在磁盘上，
   * 详情页自己会读，所以这里不需要再在内存里留一份。
   */
  meetingDirectory: string | null;
  error: string;
  /**
   * 非致命提示。比如自动生成纪要失败：转写本身是成功的，不该把整条任务判成出错。
   */
  warning: string;
  /** 需要弹窗的异常；没有时为 null。 */
  notice: Notice | null;
  /** 主动弹一个窗（会议详情页手动生成纪要失败时也用它）。 */
  notify: (notice: Notice) => void;
  /** 关掉弹窗。 */
  dismissNotice: () => void;
  /**
   * 最近一次转写实际用的后端与耗时。设置里填的是 `auto`，界面要显示的是
   * 「这次到底跑在 CPU 还是显卡上」，只有后端知道。
   */
  lastRun: AsrRunState | null;
  /** 最近一次生成纪要的耗时（秒）；没生成过为 null。 */
  summarySecs: number | null;
  /**
   * 这一轮任务是否会生成纪要。
   *
   * 流程条要按它决定显不显示「生成纪要」那一步 —— 没配大模型的人
   * 不该看到一个永远走不到的阶段。
   */
  summaryPlanned: boolean;
  /** 转写 + 纪要的总耗时。两者是先后跑的，所以直接相加。 */
  totalSecs: number | null;
  /**
   * 会议历史的版本号：每完成一次「转写 / 导入 / 停止录音」都 +1。
   * 侧栏依赖它重新拉列表 —— 任务中枢在 App 根部，列表在 Sidebar，
   * 用版本号比让 Sidebar 自己去监听一堆事件简单。
   */
  historyVersion: number;
  /** 是否处于「不可开始新任务」的处理中状态。 */
  busy: boolean;
  /**
   * 详情页手动发起的后台任务。切页、窗口重载都不会丢 —— 重载后由 `job_state` 恢复。
   */
  detailTask: DetailTask | null;
  /** 刚结束的任务（侧栏展示 8 秒）。 */
  finishedTask: FinishedTask | null;
  /** 最近一次「处理完成」的时间戳；窗口内右下角浮层靠它出现（0 = 还没完成过）。 */
  doneAt: number;
  /** 在详情页点「重新转写」：任务登记到全局，切页也看得见。 */
  retranscribeMeeting: (directory: string, title: string) => Promise<void>;
  /** 在详情页点「生成纪要」。 */
  summarizeMeeting: (directory: string, title: string) => Promise<void>;
  /** 中断详情页发起的任务。 */
  cancelDetailTask: () => Promise<void>;
  /** 有值时要弹「开始转写」选项框（录音停止 / 导入 / 重新转写共用）。 */
  transcribePrompt: TranscribePrompt | null;
  /** 用户确认选项：记住选择，然后按入口继续。 */
  confirmTranscribe: (options: TranscribeOptions) => Promise<void>;
  /** 用户点「稍后转写」：录音留在未转写；导入则什么都不做。 */
  cancelTranscribePrompt: () => void;
  startRecording: (options: RecordingOptions) => Promise<void>;
  stopRecording: () => Promise<void>;
  pauseRecording: () => Promise<void>;
  resumeRecording: () => Promise<void>;
  /** 中断正在跑的转写 / 纪要。 */
  cancelJob: () => Promise<void>;
  /** 导入一个外部音频文件：建会议目录、拷贝、转写、入库。 */
  importAudio: (path: string) => Promise<void>;
  /** 让侧栏重新拉一次会议列表（改名 / 删除后调用）。 */
  refreshHistory: () => void;
  reset: () => void;
}

const SessionContext = createContext<SessionValue | null>(null);

export function useSession(): SessionValue {
  const value = useContext(SessionContext);
  if (!value) {
    throw new Error("useSession 必须在 SessionProvider 内部使用");
  }
  return value;
}

interface ProgressPayload {
  mic_rms: number;
  mic_peak: number;
  system_rms: number;
  system_peak: number;
  capturing_system: boolean;
  duration_secs: number;
  paused: boolean;
}

export function SessionProvider({ children }: { children: ReactNode }) {
  const [phase, setPhase] = useState<JobPhase>("idle");
  const [micRms, setMicRms] = useState(0);
  const [micPeak, setMicPeak] = useState(0);
  const [systemRms, setSystemRms] = useState(0);
  const [systemPeak, setSystemPeak] = useState(0);
  const [capturingSystem, setCapturingSystem] = useState(false);
  const [durationSecs, setDurationSecs] = useState(0);
  const [statusText, setStatusText] = useState("");
  const [meetingDirectory, setMeetingDirectory] = useState<string | null>(null);
  const [error, setError] = useState("");
  const [warning, setWarning] = useState("");
  const [notice, setNotice] = useState<Notice | null>(null);
  const [historyVersion, setHistoryVersion] = useState(0);
  const [lastRun, setLastRun] = useState<AsrRunState | null>(null);
  const [summarySecs, setSummarySecs] = useState<number | null>(null);
  const [summaryPlanned, setSummaryPlanned] = useState(false);
  const [detailTask, setDetailTask] = useState<DetailTask | null>(null);
  const [transcribePrompt, setTranscribePromptState] = useState<TranscribePrompt | null>(null);
  const [finishedTask, setFinishedTask] = useState<FinishedTask | null>(null);
  const [doneAt, setDoneAt] = useState(0);

  /**
   * 这一轮任务是否被用户主动中断过。
   *
   * 用 ref 而不是 state：它只在 catch 里被读一次，不需要触发重渲染；
   * 放 state 还会因为异步回调里读到旧值而出错。
   */
  const cancelRequested = useRef(false);

  /**
   * 任务状态的镜像。
   *
   * 事件订阅只在挂载时注册一次，回调里读 state 会读到旧值；
   * 用 ref 保证「结束时该清谁、标题是什么」永远是最新的。
   */
  const detailTaskRef = useRef<DetailTask | null>(null);
  /** 弹窗挂起时的入口信息；确认/取消时读它，避免闭包拿到旧 state。 */
  const transcribePromptRef = useRef<TranscribePrompt | null>(null);
  /** 「已完成」提示的定时器；同时只有一个，重复结束直接覆盖。 */
  const finishedTimer = useRef<number | null>(null);

  /**
   * 「处理完成」：系统通知（右下角弹窗）+ 窗口内浮层。
   *
   * 系统通知受 Windows 的勿扰 / 横幅开关影响，可能只进通知中心不弹；
   * 窗口内的浮层不依赖任何系统设置，窗口可见时一定看得到。
   */
  const markDone = useCallback(() => {
    setDoneAt(Date.now());
    void notifyDone();
  }, []);

  const setTask = useCallback((next: DetailTask | null) => {
    detailTaskRef.current = next;
    setDetailTask(next);
  }, []);

  const setTranscribePrompt = useCallback((next: TranscribePrompt | null) => {
    transcribePromptRef.current = next;
    setTranscribePromptState(next);
  }, []);

  const bumpHistory = useCallback(
    () => setHistoryVersion((version) => version + 1),
    [],
  );

  const notify = useCallback((next: Notice) => setNotice(next), []);
  const dismissNotice = useCallback(() => setNotice(null), []);

  /**
   * 中断当前任务。
   *
   * 先记下「是我点的停止」，再去通知后端 —— 顺序不能反：后端可能瞬间就返回失败，
   * 那时如果标记还没置上，这次中断就会被当成真正的错误弹给用户。
   */
  const cancelJob = useCallback(async () => {
    cancelRequested.current = true;
    setStatusText("正在中断…");
    try {
      await api.cancelJob();
    } catch {
      // 任务可能刚好自己结束了，无所谓
    }
  }, []);

  /**
   * 详情页的长任务入口。任务状态放全局，详情页卸载也不影响。
   *
   * 失败时**在这里**弹窗，而不是等详情页 catch —— 用户可能已经切走了，
   * 详情页的 setError 会落在一个不存在的组件上。
   */
  const startDetailTask = useCallback(
    async (
      kind: DetailTaskKind,
      directory: string,
      title: string,
      options?: TranscribeOptions,
    ) => {
      // 新一轮任务开始：清掉上一轮的「我点过停止」，否则这次失败会被误当成中断。
      cancelRequested.current = false;
      // 录音 / 自动转写 / 自动纪要也在跑时不允许插队：它们与手动任务共用
      // 同一个取消标记和同一个 ASR 子进程槽位。
      if (
        phase === "recording" ||
        phase === "paused" ||
        phase === "saving" ||
        phase === "transcribing" ||
        phase === "summarizing"
      ) {
        notify({
          kind: "warning",
          title: "当前有任务在进行",
          message: "等录音或自动转写结束后再操作。",
        });
        return;
      }

      // 用局部变量接住，别让 TS 的控制流把 `ref.current` 收窄成 null。
      const running: DetailTask | null = detailTaskRef.current;
      if (running) {
        notify({
          kind: "warning",
          title: "有任务正在执行",
          message: `「${running.title}」还在${running.kind === "summary" ? "生成纪要" : "转写"}，等它结束再开始。`,
        });
        return;
      }

      setTask({
        kind,
        directory,
        title,
        startedAt: Date.now(),
        progress: null,
      });

      try {
        if (kind === "transcribe") {
          await api.transcribeMeeting(directory, true, options);
        } else {
          await api.summarizeMeeting(directory, true);
        }
      } catch (error) {
        // 后端在「开始前」就拒绝时不会发 job-finished（缺 Key、已有任务……），
        // 这里兜底清掉乐观状态，并把原因告诉用户。
        const active = detailTaskRef.current;
        if (active && active.directory === directory) setTask(null);
        // 「已中断」不是失败：`cancelJob` 会置位，详情页靠 job-finished 显示中性提示。
        if (cancelRequested.current) {
          cancelRequested.current = false;
          return;
        }
        notify({
          kind: "error",
          title: kind === "summary" ? "生成纪要失败" : "重新转写失败",
          message: String(error),
        });
      }
    },
    [notify, phase, setTask],
  );

  /** 详情页点「重新转写」：先弹选项，确认后才真正开始。 */
  const retranscribeMeeting = useCallback(
    async (directory: string, title: string) => {
      setTranscribePrompt({ kind: "retranscribe", directory, title });
    },
    [setTranscribePrompt],
  );

  const summarizeMeeting = useCallback(
    (directory: string, title: string) => startDetailTask("summary", directory, title),
    [startDetailTask],
  );

  /** 中断详情页的任务；与录音流水线共用同一个后端取消入口。 */
  const cancelDetailTask = useCallback(async () => {
    await cancelJob();
  }, [cancelJob]);

  /** 开始新任务时把上一轮的耗时/后端清掉，免得旧数字挂在新任务上。 */
  const clearRunInfo = useCallback(() => {
    setLastRun(null);
    setSummarySecs(null);
  }, []);

  const clearLevels = useCallback(() => {
    setMicRms(0);
    setMicPeak(0);
    setSystemRms(0);
    setSystemPeak(0);
  }, []);

  // 事件订阅挂在 Provider 上（App 生命周期内始终有效），
  // 所以切页既不会中断任务，也不会丢失进度。
  useEffect(() => {
    const subscriptions = [
      listen<ProgressPayload>("recording-progress", (event) => {
        setMicRms(event.payload.mic_rms);
        setMicPeak(event.payload.mic_peak);
        setSystemRms(event.payload.system_rms);
        setSystemPeak(event.payload.system_peak);
        setCapturingSystem(event.payload.capturing_system);
        setDurationSecs(event.payload.duration_secs);
      }),
      listen<{ state: string }>("recording-state", (event) => {
        // 后端回到 idle 由 stopRecording 的流程自行接管，这里只同步录音/暂停两态。
        if (event.payload.state === "recording") setPhase("recording");
        else if (event.payload.state === "paused") setPhase("paused");
      }),
      listen("asr-started", () => setStatusText("正在加载模型并转写…")),
      // 后端在转写真正跑完之后才报「实际用了哪个后端、哪块卡、花了多久」。
      listen<AsrFinished>("asr-finished", (event) => {
        setLastRun({
          backend: event.payload.backend,
          device: event.payload.device,
          secs: event.payload.secs,
        });
      }),
      listen<SummaryFinished>("summary-finished", (event) => {
        setSummarySecs(event.payload.secs);
      }),
      // 详情页手动任务的权威来源：即使前端是乐观置上的，也以后端这条为准。
      listen<{
        kind: DetailTaskKind;
        directory: string;
        title: string;
        started_at: number;
      }>("job-started", (event) => {
        const payload = event.payload;
        setTask({
          kind: payload.kind,
          directory: payload.directory,
          title: payload.title,
          startedAt: payload.started_at * 1000,
          progress: null,
          stage: null,
        });
      }),
      listen<{ stage: string }>("asr-stage", (event) => {
        if (event.payload.stage !== "diarize") return;
        const active = detailTaskRef.current;
        if (active && active.kind === "transcribe") {
          setTask({ ...active, stage: "diarize" });
        } else {
          // 录音 / 导入流水线没有 detailTask，改状态文字即可。
          setStatusText("正在区分说话人，请稍候…");
        }
      }),
      listen<{
        stage: string;
        current: number;
        total: number;
        directory: string;
      }>("summary-progress", (event) => {
        const payload = event.payload;
        const active = detailTaskRef.current;
        // 只有正在跑的这场会议的进度才更新；别把别处的进度画到自己头上。
        if (!active || active.directory !== payload.directory) return;
        setTask({
          ...active,
          progress: {
            stage: payload.stage,
            current: payload.current,
            total: payload.total,
          },
        });
      }),
      listen<{
        kind: DetailTaskKind;
        directory: string;
        cancelled: boolean;
        error: string | null;
        secs: number | null;
      }>("job-finished", (event) => {
        const payload = event.payload;
        const active = detailTaskRef.current;
        setTask(null);
        bumpHistory();
        setFinishedTask({
          kind: payload.kind,
          directory: payload.directory,
          title:
            active?.title ??
            payload.directory.split(/[\/]/).filter(Boolean).pop() ??
            payload.directory,
          cancelled: payload.cancelled,
          error: payload.error,
          secs: payload.secs,
        });
        if (!payload.cancelled && !payload.error) markDone();
        if (finishedTimer.current != null) window.clearTimeout(finishedTimer.current);
        finishedTimer.current = window.setTimeout(() => setFinishedTask(null), 8000);
      }),
    ];
    return () => {
      subscriptions.forEach((subscription) =>
        subscription.then((unlisten) => unlisten()),
      );
      if (finishedTimer.current != null) window.clearTimeout(finishedTimer.current);
    };
  }, [bumpHistory, setTask]);

  /**
   * 录音时的「别忘了我在录」提示：窗口标题带计时 + 任务栏图标叠红点。
   *
   * 开会的人很容易把窗口切走甚至最小化，回来就忘了点停止；
   * 标题在任务栏悬停和 Alt+Tab 里都看得见，红点让最小化状态下也一眼可辨。
   * 离开录音态（保存中 / 转写中 / 空闲）就恢复原状。
   */
  useEffect(() => {
    const win = getCurrentWindow();
    if (phase === "recording" || phase === "paused") {
      const label = phase === "paused" ? "已暂停" : "录音中";
      win.setTitle(`● ${label} ${formatDuration(durationSecs)}`).catch(() => {});
    } else {
      win.setTitle("知更鸟").catch(() => {});
    }
  }, [phase, durationSecs]);

  useEffect(() => {
    const recording = phase === "recording" || phase === "paused";
    api.setRecordingBadge(recording).catch(() => {});
  }, [phase]);

  // 重新挂载（例如开发时热更新、窗口重载）后与后端实际状态对齐：
  // 录音状态之外，还要把可能仍在跑的后台任务恢复出来。
  useEffect(() => {
    api
      .jobState()
      .then((snapshot) => {
        if (!snapshot) return;
        setTask({
          kind: snapshot.kind,
          directory: snapshot.directory,
          title: snapshot.title,
          startedAt: snapshot.started_at * 1000,
          progress: null,
          stage: null,
        });
      })
      .catch(() => {});
    api
      .recordingState()
      .then((snapshot) => {
        if (snapshot.state === "recording") setPhase("recording");
        else if (snapshot.state === "paused") setPhase("paused");
        setCapturingSystem(snapshot.capturing_system);
      })
      .catch(() => {});
  }, []);

  /**
   * 这一轮任务会不会生成纪要 —— 流程条按它决定显不显示「生成纪要」那一步。
   *
   * 开关开着但没填 API Key 时**不算**：那一步永远走不到，不该排进流程条。
   */
  function summaryIsPlanned(config: AppConfig | null): boolean {
    return Boolean(config?.generate_summary && config.api_key.trim());
  }

  /**
   * 转写之后的「自动生成纪要」这一步。**录音和导入共用**它，
   * 两条路径的行为才不会再次跑偏。
   *
   * 纪要是「锦上添花」：失败只提示 + 弹窗，不推翻已经成功的转写。
   *
   * @returns 是否被用户中断（调用方据此不再宣告「转写完成」）
   */
  const runSummaryStep = useCallback(
    async (directory: string, config: AppConfig | null): Promise<boolean> => {
      if (!config?.generate_summary) return false;
      if (!config.api_key.trim()) {
        setWarning(
          "已跳过自动生成纪要：还没有配置大模型 API Key（去「设置」填写，或关掉这个开关）",
        );
        return false;
      }
      // 独立阶段，流程条才会从「转写」走到「生成纪要」。
      setPhase("summarizing");
      setStatusText("正在生成会议纪要…");
      try {
        await api.generateSummary(directory);
        return false;
      } catch (err) {
        if (cancelRequested.current) {
          setStatusText("已中断");
          setPhase("cancelled");
          return true;
        }
        const message = String(err);
        setWarning(`纪要生成失败：${message}`);
        // 弹窗，别只留一行小字 —— 用户错过它就会以为「跑完了但什么都没生成」。
        setNotice({ kind: "warning", title: "纪要生成失败", message });
        return false;
      } finally {
        bumpHistory();
      }
    },
    [bumpHistory],
  );

  const runTranscription = useCallback(
    async (directory: string, options: TranscribeOptions) => {
      setError("");
      setWarning("");
      setNotice(null);
      clearRunInfo();
      setMeetingDirectory(directory);

      // 用户可能在「保存录音」那一步就点了停止。录音已经落盘，别再往下跑转写。
      if (cancelRequested.current) {
        setStatusText("已中断：录音已保存，但没有转写");
        setPhase("cancelled");
        return;
      }

      setPhase("transcribing");
      setStatusText("正在转写，请稍候…");

      // 先读配置：流程条要靠它决定显不显示「生成纪要」这一步，
      // 等转写完再读就来不及了。读失败按「不生成」处理。
      const config = await api.getConfig().catch(() => null);
      setSummaryPlanned(summaryIsPlanned(config));

      try {
        await api.transcribeMeeting(directory, false, options);
      } catch (err) {
        if (cancelRequested.current) {
          setStatusText("已中断：这场会议没有转写结果");
          setPhase("cancelled");
          return;
        }
        setError(String(err));
        setStatusText("");
        setPhase("error");
        return;
      } finally {
        bumpHistory();
      }

      if (await runSummaryStep(directory, config)) return;

      markDone();
      setStatusText("转写完成");
      setPhase("done");
    },
    [bumpHistory, clearRunInfo, markDone, runSummaryStep],
  );

  /**
   * 导入一个外部音频。
   *
   * 转写之后的收尾（要不要自动生成纪要）必须和录音走**同一套**逻辑 ——
   * 之前这里是单独写的，压根没调 `generateSummary`，于是「自动生成纪要」
   * 在导入模式下静默失效：没有纪要、历史里没有纪要标签、流程条也少一格。
   */
  const runImport = useCallback(
    async (path: string, options: TranscribeOptions) => {
      if (detailTaskRef.current) {
        notify({
          kind: "warning",
          title: "有任务正在执行",
          message: `「${detailTaskRef.current.title}」还在处理中，等它结束再导入。`,
        });
        return;
      }
      setError("");
      setWarning("");
      setNotice(null);
      cancelRequested.current = false;
      clearRunInfo();
      setMeetingDirectory(null);
      clearLevels();
      setCapturingSystem(false);
      setDurationSecs(0);

      // 同样先读配置：导入也会走「生成纪要」这一步，流程条要提前排上。
      const config = await api.getConfig().catch(() => null);
      setSummaryPlanned(summaryIsPlanned(config));

      setPhase("transcribing");
      setStatusText("正在导入并转写，请稍候…");

      let directory: string;
      try {
        const outcome = await api.importAudio(path, options);
        directory = outcome.directory;
        setMeetingDirectory(outcome.directory);
        setDurationSecs(outcome.transcript.duration_secs ?? 0);
      } catch (err) {
        if (cancelRequested.current) {
          setStatusText("已中断：音频已归档，但没有转写");
          setPhase("cancelled");
          return;
        }
        setError(String(err));
        setStatusText("");
        setPhase("error");
        return;
      } finally {
        bumpHistory();
      }

      if (await runSummaryStep(directory, config)) return;

      markDone();
      setStatusText("转写完成");
      setPhase("done");
    },
    [bumpHistory, clearLevels, clearRunInfo, markDone, notify, runSummaryStep],
  );

  /**
   * 弹窗确认：记住这次的选择（下次预填），再按来源继续。
   *
   * 记住选择不是「默认开启」—— 下次弹窗默认值会变成这次勾的，但用户仍可改。
   */
  const confirmTranscribe = useCallback(
    async (options: TranscribeOptions) => {
      const prompt = transcribePromptRef.current;
      if (!prompt) return;
      setTranscribePrompt(null);

      // 预填用，失败不影响本次任务。
      api
        .getConfig()
        .then((config) =>
          api.saveConfig({
            ...config,
            diarize: options.diarize,
            diarize_speakers: options.speakers,
          }),
        )
        .catch(() => {});

      if (prompt.kind === "recording" && prompt.directory) {
        await runTranscription(prompt.directory, options);
      } else if (prompt.kind === "import" && prompt.file) {
        await runImport(prompt.file, options);
      } else if (prompt.kind === "retranscribe" && prompt.directory) {
        await startDetailTask(
          "transcribe",
          prompt.directory,
          prompt.title ?? "",
          options,
        );
      }
    },
    [runImport, runTranscription, setTranscribePrompt, startDetailTask],
  );

  /** 用户点「稍后转写」：录音留在未转写；导入则什么都不做。 */
  const cancelTranscribePrompt = useCallback(() => {
    const prompt = transcribePromptRef.current;
    setTranscribePrompt(null);
    if (prompt?.kind === "recording") {
      setPhase("idle");
      setStatusText("录音已保存，本次没有转写");
      setMeetingDirectory(prompt.directory ?? null);
    } else if (prompt?.kind === "import") {
      setPhase("idle");
      setStatusText("");
    }
  }, [setTranscribePrompt]);

  /** 「导入音频」只负责弹选项框；真正的拷贝 + 转写在 `runImport` 里。 */
  const importAudio = useCallback(
    async (path: string) => {
      if (detailTaskRef.current) {
        notify({
          kind: "warning",
          title: "有任务正在执行",
          message: `「${detailTaskRef.current.title}」还在处理中，等它结束再导入。`,
        });
        return;
      }
      setTranscribePrompt({ kind: "import", file: path });
    },
    [notify, setTranscribePrompt],
  );

  const startRecording = useCallback(
    async (options: RecordingOptions) => {
      if (detailTaskRef.current) {
        notify({
          kind: "warning",
          title: "有任务正在执行",
          message: `「${detailTaskRef.current.title}」还在处理中，等它结束再开始录音。`,
        });
        return;
      }
      setError("");
      setWarning("");
      setNotice(null);
      cancelRequested.current = false;
      clearRunInfo();
      setMeetingDirectory(null);
      clearLevels();
      setDurationSecs(0);
      setSummaryPlanned(false); // 「生成纪要」由 runTranscription 按配置决定
      setCapturingSystem(options.captureSystem);
      setStatusText("录音中");
      try {
        await api.startRecording(options);
        setPhase("recording");
      } catch (err) {
        setCapturingSystem(false);
        setError(String(err));
        setStatusText("");
        setPhase("error");
      }
    },
    [clearLevels, clearRunInfo],
  );

  const stopRecording = useCallback(async () => {
    setPhase("saving");
    setStatusText("正在保存录音…");
    clearLevels();
    try {
      const outcome = await api.stopRecording();
      setDurationSecs(outcome.duration_secs);
      // 录音已经落盘，即便转写失败，这场会议也该出现在历史里。
      bumpHistory();
      // 不直接转写：先问一句「要不要区分说话人、几个人」。
      setMeetingDirectory(outcome.directory);
      setPhase("idle");
      setStatusText("录音已保存，等待选择转写方式");
      setTranscribePrompt({ kind: "recording", directory: outcome.directory });
    } catch (err) {
      setError(String(err));
      setStatusText("");
      setPhase("error");
    }
  }, [bumpHistory, clearLevels, setTranscribePrompt]);

  const pauseRecording = useCallback(async () => {
    try {
      await api.pauseRecording();
      setPhase("paused");
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const resumeRecording = useCallback(async () => {
    try {
      await api.resumeRecording();
      setPhase("recording");
    } catch (err) {
      setError(String(err));
    }
  }, []);

  const reset = useCallback(() => {
    setPhase("idle");
    cancelRequested.current = false;
    clearLevels();
    clearRunInfo();
    setCapturingSystem(false);
    setDurationSecs(0);
    setStatusText("");
    setMeetingDirectory(null);
    setError("");
    setWarning("");
    setNotice(null);
    setSummaryPlanned(false);
  }, [clearLevels, clearRunInfo]);

  const value = useMemo<SessionValue>(
    () => ({
      phase,
      micRms,
      micPeak,
      systemRms,
      systemPeak,
      capturingSystem,
      durationSecs,
      statusText,
      meetingDirectory,
      error,
      warning,
      notice,
      notify,
      dismissNotice,
      lastRun,
      summarySecs,
      summaryPlanned,
      totalSecs: lastRun
        ? lastRun.secs + (summarySecs ?? 0)
        : summarySecs,
      historyVersion,
      busy:
        phase === "saving" ||
        phase === "transcribing" ||
        phase === "summarizing",
      detailTask,
      finishedTask,
      doneAt,
      transcribePrompt,
      confirmTranscribe,
      cancelTranscribePrompt,
      retranscribeMeeting,
      summarizeMeeting,
      cancelDetailTask,
      startRecording,
      stopRecording,
      pauseRecording,
      resumeRecording,
      cancelJob,
      importAudio,
      refreshHistory: bumpHistory,
      reset,
    }),
    [
      phase,
      micRms,
      micPeak,
      systemRms,
      systemPeak,
      capturingSystem,
      durationSecs,
      statusText,
      meetingDirectory,
      error,
      warning,
      notice,
      notify,
      dismissNotice,
      lastRun,
      summarySecs,
      summaryPlanned,
      historyVersion,
      detailTask,
      finishedTask,
      transcribePrompt,
      confirmTranscribe,
      cancelTranscribePrompt,
      retranscribeMeeting,
      summarizeMeeting,
      cancelDetailTask,
      startRecording,
      stopRecording,
      pauseRecording,
      resumeRecording,
      cancelJob,
      importAudio,
      bumpHistory,
      reset,
    ],
  );

  return (
    <SessionContext.Provider value={value}>{children}</SessionContext.Provider>
  );
}
