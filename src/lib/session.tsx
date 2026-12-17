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
import type { AppConfig, RecordingOptions } from "./types";

/**
 * 录音本身所处的阶段。
 *
 * 转写 / 纪要已经改成后台任务（见 `ActiveTask`）：录音结束后可以立刻开始下一场，
 * 上一场的处理不会把录音页锁住。所以 `phase` 只描述麦克风录制过程。
 */
export type JobPhase = "idle" | "recording" | "paused" | "saving" | "error";

/** 后台任务快照（转写 / 生成纪要）。 */
export interface ActiveTask {
  /** 后端任务 id；取消与事件匹配都用它。 */
  id: number;
  kind: DetailTaskKind;
  directory: string;
  title: string;
  /** 毫秒时间戳，前端算「已运行」用。 */
  startedAt: number;
  /** 纪要的分段进度；转写没有百分比，为 null。 */
  progress: { stage: string; current: number; total: number } | null;
  /** 转写任务的子阶段：`diarize` 表示正在区分说话人。 */
  stage?: "diarize" | null;
  /** 详情页手动发起（true）还是录音 / 导入流水线（false）。 */
  manual: boolean;
}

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

/** 后端取消任务后统一返回「已中断」；不要把它当成真正的错误弹窗。 */
function isCancelledError(error: unknown): boolean {
  return String(error).includes("已中断");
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
  /** 可选会议背景资料：随转写后自动生成的纪要一起发给大模型。 */
  references?: string[];
  notes?: string[];
}

/** 详情页手动发起的长任务。 */
export type DetailTaskKind = "transcribe" | "summary";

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
  /** 当前状态的中文说明，可直接展示。 */
  statusText: string;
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
   * 会议历史的版本号：每完成一次「转写 / 导入 / 停止录音」都 +1。
   * 侧栏依赖它重新拉列表 —— 任务中枢在 App 根部，列表在 Sidebar，
   * 用版本号比让 Sidebar 自己去监听一堆事件简单。
   */
  historyVersion: number;
  /** 当前所有在后台跑的转写 / 纪要任务（可以同时有多个）。 */
  tasks: ActiveTask[];
  /** 刚结束的任务（侧栏展示 8 秒）。 */
  finishedTask: FinishedTask | null;
  /** 最近一次「处理完成」的时间戳；窗口内右下角浮层靠它出现（0 = 还没完成过）。 */
  doneAt: number;
  /** 在详情页点「重新转写」：任务登记到全局，切页也看得见。 */
  retranscribeMeeting: (directory: string, title: string) => Promise<void>;
  /** 在详情页点「生成纪要」；references 是参考文档路径，notes 是直接粘贴的文字。 */
  summarizeMeeting: (
    directory: string,
    title: string,
    references?: string[],
    notes?: string[],
    promptOverride?: string | null,
  ) => Promise<void>;
  /** 对话调整纪要：按用户要求修订，成功返回 true。 */
  refineMeeting: (
    directory: string,
    instruction: string,
    references?: string[],
    notes?: string[],
  ) => Promise<boolean>;
  /** 中断指定后台任务（只取消这一个，不影响别的任务与录音）。 */
  cancelTask: (id: number) => Promise<void>;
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
  /** 导入一个外部音频文件：建会议目录、拷贝、转写、入库。 */
  importAudio: (path: string) => Promise<void>;
  /** 让侧栏重新拉一次会议列表（改名 / 删除后调用）。 */
  refreshHistory: () => void;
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

interface JobStartedPayload {
  id: number;
  kind: DetailTaskKind;
  directory: string;
  title: string;
  /** Unix 秒。 */
  started_at: number;
  manual: boolean;
}

interface JobFinishedPayload {
  id: number;
  kind: DetailTaskKind;
  directory: string;
  title: string;
  manual: boolean;
  cancelled: boolean;
  error: string | null;
  secs: number | null;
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
  const [error, setError] = useState("");
  const [warning, setWarning] = useState("");
  const [notice, setNotice] = useState<Notice | null>(null);
  const [historyVersion, setHistoryVersion] = useState(0);
  const [tasks, setTasks] = useState<ActiveTask[]>([]);
  const [transcribePrompt, setTranscribePromptState] = useState<TranscribePrompt | null>(null);
  const [finishedTask, setFinishedTask] = useState<FinishedTask | null>(null);
  const [doneAt, setDoneAt] = useState(0);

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

  const clearLevels = useCallback(() => {
    setMicRms(0);
    setMicPeak(0);
    setSystemRms(0);
    setSystemPeak(0);
  }, []);

  /** 取消一个指定的后台任务；别的任务和正在进行的录音不受影响。 */
  const cancelTask = useCallback(async (id: number) => {
    try {
      await api.cancelJob(id);
    } catch {
      // 任务可能刚好自己结束了，无所谓
    }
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
      // 所有任务（手动 + 流水线）开始 / 结束都以这里为准。
      listen<JobStartedPayload>("job-started", (event) => {
        const payload = event.payload;
        const task: ActiveTask = {
          id: payload.id,
          kind: payload.kind,
          directory: payload.directory,
          title: payload.title,
          startedAt: payload.started_at * 1000,
          progress: null,
          stage: null,
          manual: payload.manual,
        };
        setTasks((previous) => {
          if (previous.some((item) => item.id === task.id)) {
            return previous.map((item) =>
              item.id === task.id ? { ...item, ...task } : item,
            );
          }
          return [...previous, task];
        });
      }),
      listen<{ stage: string; id?: number }>("asr-stage", (event) => {
        if (event.payload.stage !== "diarize") return;
        const id = event.payload.id;
        if (id == null) return;
        setTasks((previous) =>
          previous.map((item) =>
            item.id === id ? { ...item, stage: "diarize" } : item,
          ),
        );
      }),
      listen<{
        id?: number;
        stage: string;
        current: number;
        total: number;
        directory: string;
      }>("summary-progress", (event) => {
        const payload = event.payload;
        setTasks((previous) =>
          previous.map((item) => {
            const matches =
              payload.id != null
                ? item.id === payload.id
                : item.directory === payload.directory && item.kind === "summary";
            if (!matches) return item;
            return {
              ...item,
              progress: {
                stage: payload.stage,
                current: payload.current,
                total: payload.total,
              },
            };
          }),
        );
      }),
      listen<JobFinishedPayload>("job-finished", (event) => {
        const payload = event.payload;
        setTasks((previous) => previous.filter((item) => item.id !== payload.id));
        bumpHistory();
        setFinishedTask({
          kind: payload.kind,
          directory: payload.directory,
          title: payload.title || payload.directory.split(/[\\/]/).filter(Boolean).pop() || payload.directory,
          cancelled: payload.cancelled,
          error: payload.error,
          secs: payload.secs,
        });
        // 详情页手动任务在这里弹「处理完成」；流水线要等转写 + 纪要整条跑完，
        // 由发起它的包装函数调用 markDone（否则转写完成、纪要还没开始时就会误弹）。
        if (payload.manual && !payload.cancelled && !payload.error) markDone();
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
  }, [bumpHistory, markDone]);

  /**
   * 录音时的「别忘了我在录」提示：窗口标题带计时 + 任务栏图标叠红点。
   *
   * 开会的人很容易把窗口切走甚至最小化，回来就忘了点停止；
   * 标题在任务栏悬停和 Alt+Tab 里都看得见，红点让最小化状态下也一眼可辨。
   * 离开录音态（保存中 / 空闲）就恢复原状。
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
      .then((snapshots) => {
        if (!Array.isArray(snapshots)) return;
        setTasks(
          snapshots.map((snapshot) => ({
            id: snapshot.id,
            kind: snapshot.kind,
            directory: snapshot.directory,
            title: snapshot.title,
            startedAt: snapshot.started_at * 1000,
            progress: null,
            stage: null,
            manual: snapshot.manual,
          })),
        );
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
   * 从详情页发起的后台任务。不再限制「同一时间只能一个」：后端按会议目录
   * 互斥，不同会议可以并行。失败但若不是用户取消，就弹窗说明原因。
   */
  const startDetailTask = useCallback(
    async (
      kind: DetailTaskKind,
      directory: string,
      options?: TranscribeOptions,
      references?: string[],
      notes?: string[],
      promptOverride?: string | null,
    ) => {
      try {
        if (kind === "transcribe") {
          await api.transcribeMeeting(directory, true, options);
        } else {
          await api.summarizeMeeting(
            directory,
            true,
            references,
            notes,
            promptOverride,
          );
        }
      } catch (error) {
        if (isCancelledError(error)) return;
        notify({
          kind: "error",
          title: kind === "summary" ? "生成纪要失败" : "重新转写失败",
          message: String(error),
        });
      }
    },
    [notify],
  );

  /** 详情页点「重新转写」：先弹选项，确认后才真正开始。 */
  const retranscribeMeeting = useCallback(
    async (directory: string, title: string) => {
      setTranscribePrompt({ kind: "retranscribe", directory, title });
    },
    [setTranscribePrompt],
  );

  const summarizeMeeting = useCallback(
    (
      directory: string,
      _title: string,
      references?: string[],
      notes?: string[],
      promptOverride?: string | null,
    ) =>
      startDetailTask(
        "summary",
        directory,
        undefined,
        references,
        notes,
        promptOverride,
      ),
    [startDetailTask],
  );

  /** 对话调整现有纪要；失败弹窗说明原因，成功则返回 true。 */
  const refineMeeting = useCallback(
    async (
      directory: string,
      instruction: string,
      references?: string[],
      notes?: string[],
    ): Promise<boolean> => {
      try {
        await api.refineSummary(directory, instruction, true, references, notes);
        return true;
      } catch (error) {
        if (isCancelledError(error)) return false;
        notify({
          kind: "error",
          title: "调整纪要失败",
          message: String(error),
        });
        return false;
      }
    },
    [notify],
  );

  /**
   * 转写完成后的自动纪要这一步（录音和导入共用）。
   * 返回 "cancelled" 时调用方不再宣告「处理完成」。
   */
  const runAutoSummary = useCallback(
    async (
      directory: string,
      config: AppConfig | null,
      references?: string[],
      notes?: string[],
    ): Promise<"ok" | "cancelled"> => {
      if (!config?.generate_summary) return "ok";
      if (!config.api_key.trim()) {
        setWarning(
          "已跳过自动生成纪要：还没有配置大模型 API Key（去「设置」填写，或关掉这个开关）",
        );
        return "ok";
      }
      try {
        await api.generateSummary(directory, false, references, notes);
        return "ok";
      } catch (err) {
        if (isCancelledError(err)) return "cancelled";
        const message = String(err);
        setWarning(`纪要生成失败：${message}`);
        // 弹窗，别只留一行小字 —— 用户错过它就会以为「跑完了但什么都没生成」。
        setNotice({ kind: "warning", title: "纪要生成失败", message });
        return "ok";
      }
    },
    [],
  );

  const runTranscription = useCallback(
    async (directory: string, options: TranscribeOptions) => {
      setError("");
      setWarning("");
      setNotice(null);
      setStatusText("");

      const config = await api.getConfig().catch(() => null);
      try {
        await api.transcribeMeeting(directory, false, options);
      } catch (err) {
        bumpHistory();
        if (isCancelledError(err)) return;
        notify({ kind: "error", title: "转写失败", message: String(err) });
        return;
      }

      const outcome = await runAutoSummary(
        directory,
        config,
        options.references,
        options.notes,
      );
      if (outcome === "ok") markDone();
    },
    [bumpHistory, markDone, notify, runAutoSummary],
  );

  /**
   * 导入一个外部音频。流程和录音流水线一致：后台转写（可取消），
   * 完成后再按配置自动生成纪要。
   */
  const runImport = useCallback(
    async (path: string, options: TranscribeOptions) => {
      setError("");
      setWarning("");
      setNotice(null);
      setStatusText("");

      const config = await api.getConfig().catch(() => null);
      let directory: string;
      try {
        const outcome = await api.importAudio(path, options);
        directory = outcome.directory;
      } catch (err) {
        bumpHistory();
        if (isCancelledError(err)) return;
        notify({ kind: "error", title: "导入转写失败", message: String(err) });
        return;
      }

      const outcome = await runAutoSummary(
        directory,
        config,
        options.references,
        options.notes,
      );
      if (outcome === "ok") markDone();
    },
    [bumpHistory, markDone, notify, runAutoSummary],
  );

  /**
   * 弹窗确认：记住这次的选择（下次预填），再按来源继续。
   *
   * 处理过程放到后台，不阻塞新的录音 —— 这里 fire-and-forget 启动后立刻返回，
   * 进度与结果由后端的 job-started / job-finished 事件驱动侧栏与录音页。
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
        void runTranscription(prompt.directory, options);
      } else if (prompt.kind === "import" && prompt.file) {
        void runImport(prompt.file, options);
      } else if (prompt.kind === "retranscribe" && prompt.directory) {
        void startDetailTask("transcribe", prompt.directory, options);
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
    } else if (prompt?.kind === "import") {
      setPhase("idle");
      setStatusText("");
    }
  }, [setTranscribePrompt]);

  /** 「导入音频」只负责弹选项框；真正的拷贝 + 转写在 `runImport` 里。 */
  const importAudio = useCallback(
    async (path: string) => {
      setTranscribePrompt({ kind: "import", file: path });
    },
    [setTranscribePrompt],
  );

  const startRecording = useCallback(
    async (options: RecordingOptions) => {
      setError("");
      setWarning("");
      setNotice(null);
      clearLevels();
      setDurationSecs(0);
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
    [clearLevels],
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
      setPhase("idle");
      setStatusText("录音已保存，请选择转写方式");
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
      error,
      warning,
      notice,
      notify,
      dismissNotice,
      historyVersion,
      tasks,
      finishedTask,
      doneAt,
      transcribePrompt,
      confirmTranscribe,
      cancelTranscribePrompt,
      retranscribeMeeting,
      summarizeMeeting,
      refineMeeting,
      cancelTask,
      startRecording,
      stopRecording,
      pauseRecording,
      resumeRecording,
      importAudio,
      refreshHistory: bumpHistory,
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
      error,
      warning,
      notice,
      notify,
      dismissNotice,
      historyVersion,
      tasks,
      finishedTask,
      doneAt,
      transcribePrompt,
      confirmTranscribe,
      cancelTranscribePrompt,
      retranscribeMeeting,
      summarizeMeeting,
      refineMeeting,
      cancelTask,
      startRecording,
      stopRecording,
      pauseRecording,
      resumeRecording,
      importAudio,
      bumpHistory,
    ],
  );

  return (
    <SessionContext.Provider value={value}>{children}</SessionContext.Provider>
  );
}
