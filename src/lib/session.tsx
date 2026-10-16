import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { listen } from "@tauri-apps/api/event";
import * as api from "./api";
import type { AsrFinished, RecordingOptions, SummaryFinished } from "./types";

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
  const [historyVersion, setHistoryVersion] = useState(0);
  const [lastRun, setLastRun] = useState<AsrRunState | null>(null);
  const [summarySecs, setSummarySecs] = useState<number | null>(null);
  const [summaryPlanned, setSummaryPlanned] = useState(false);

  const bumpHistory = useCallback(
    () => setHistoryVersion((version) => version + 1),
    [],
  );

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

  const runTranscription = useCallback(
    async (directory: string) => {
      setError("");
      setWarning("");
      clearRunInfo();
      setMeetingDirectory(directory);
      setPhase("transcribing");
      setStatusText("正在转写，请稍候…");

      // 先读配置：流程条要靠它决定显不显示「生成纪要」这一步，
      // 等转写完再读就来不及了。读失败按「不生成」处理。
      const config = await api.getConfig().catch(() => null);
      setSummaryPlanned(
        Boolean(config?.generate_summary && config.api_key.trim()),
      );

      try {
        await api.transcribeMeeting(directory);
      } catch (err) {
        setError(String(err));
        setStatusText("");
        setPhase("error");
        return;
      } finally {
        bumpHistory();
      }

      // 自动生成纪要是「锦上添花」：失败只提示，不推翻已经成功的转写。
      if (config?.generate_summary) {
        if (!config.api_key.trim()) {
          setWarning(
            "已跳过自动生成纪要：还没有配置大模型 API Key（去「设置」填写，或关掉这个开关）",
          );
        } else {
          // 独立阶段，流程条才会从「转写」走到「生成纪要」。
          setPhase("summarizing");
          setStatusText("正在生成会议纪要…");
          try {
            await api.generateSummary(directory);
          } catch (err) {
            setWarning(`纪要生成失败：${err}`);
          } finally {
            bumpHistory();
          }
        }
      }

      setStatusText("转写完成");
      setPhase("done");
    },
    [bumpHistory, clearRunInfo],
  );

  const importAudio = useCallback(
    async (path: string) => {
      setError("");
      setWarning("");
      clearRunInfo();
      setMeetingDirectory(null);
      clearLevels();
      setCapturingSystem(false);
      setDurationSecs(0);
      setSummaryPlanned(false); // 导入不走自动纪要，流程条别多一格
      setPhase("transcribing");
      setStatusText("正在导入并转写，请稍候…");
      try {
        const outcome = await api.importAudio(path);
        setMeetingDirectory(outcome.directory);
        setDurationSecs(outcome.transcript.duration_secs ?? 0);
        setStatusText("转写完成");
        setPhase("done");
      } catch (err) {
        setError(String(err));
        setStatusText("");
        setPhase("error");
      } finally {
        bumpHistory();
      }
    },
    [bumpHistory, clearLevels, clearRunInfo],
  );

  const startRecording = useCallback(
    async (options: RecordingOptions) => {
      setError("");
      setWarning("");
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
    clearLevels();
    clearRunInfo();
    setCapturingSystem(false);
    setDurationSecs(0);
    setStatusText("");
    setMeetingDirectory(null);
    setError("");
    setWarning("");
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
      lastRun,
      summarySecs,
      summaryPlanned,
      historyVersion,
      startRecording,
      stopRecording,
      pauseRecording,
      resumeRecording,
      importAudio,
      bumpHistory,
      reset,
    ],
  );

  return (
    <SessionContext.Provider value={value}>{children}</SessionContext.Provider>
  );
}
