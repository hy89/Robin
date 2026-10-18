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
import * as api from "./api";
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

/** 最近一次转写实际跑在哪、跑了多久（来自后端的 `asr-finished`）。 */
export interface AsrRunState {
  /** 后端名：CPU / Vulkan / CUDA。 */
  backend: string;
  /** 设备名，如 `NVIDIA GeForce GTX 1060`；CPU 后端为 null。 */
  device: string | null;
  /** 转写耗时（秒）。 */
  secs: number;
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

  /**
   * 这一轮任务是否被用户主动中断过。
   *
   * 用 ref 而不是 state：它只在 catch 里被读一次，不需要触发重渲染；
   * 放 state 还会因为异步回调里读到旧值而出错。
   */
  const cancelRequested = useRef(false);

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
    ];
    return () => {
      subscriptions.forEach((subscription) =>
        subscription.then((unlisten) => unlisten()),
      );
    };
  }, []);

  // 重新挂载（例如开发时热更新）后与后端实际状态对齐。
  useEffect(() => {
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
    async (directory: string) => {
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
        await api.transcribeMeeting(directory);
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

      setStatusText("转写完成");
      setPhase("done");
    },
    [bumpHistory, clearRunInfo, runSummaryStep],
  );

  /**
   * 导入一个外部音频。
   *
   * 转写之后的收尾（要不要自动生成纪要）必须和录音走**同一套**逻辑 ——
   * 之前这里是单独写的，压根没调 `generateSummary`，于是「自动生成纪要」
   * 在导入模式下静默失效：没有纪要、历史里没有纪要标签、流程条也少一格。
   */
  const importAudio = useCallback(
    async (path: string) => {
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
        const outcome = await api.importAudio(path);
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

      setStatusText("转写完成");
      setPhase("done");
    },
    [bumpHistory, clearLevels, clearRunInfo, runSummaryStep],
  );

  const startRecording = useCallback(
    async (options: RecordingOptions) => {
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
      await runTranscription(outcome.directory);
    } catch (err) {
      setError(String(err));
      setStatusText("");
      setPhase("error");
    }
  }, [bumpHistory, clearLevels, runTranscription]);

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
