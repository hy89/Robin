import { useEffect, useState, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  appPaths,
  asrInfo,
  getConfig,
  revealLogFolder,
  saveConfig,
  summaryPromptDefault,
} from "../lib/api";

import type { AppConfig, AppPaths, AsrInfo, Provider } from "../lib/types";
import DevicePicker from "./DevicePicker";

const PROVIDERS: { value: Provider; label: string }[] = [
  { value: "OpenAiCompatible", label: "OpenAI 兼容（OpenAI / DeepSeek / Ollama / vLLM…）" },
  { value: "Anthropic", label: "Anthropic" },
];

export default function SettingsView() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [info, setInfo] = useState<AsrInfo | null>(null);
  const [paths, setPaths] = useState<AppPaths | null>(null);
  const [saved, setSaved] = useState(false);
  /** 有没有改了还没保存的项 —— 按钮常驻在底部，需要这个提示。 */
  const [dirty, setDirty] = useState(false);
  const [error, setError] = useState("");
  const [logError, setLogError] = useState("");
  const [openingLogs, setOpeningLogs] = useState(false);

  useEffect(() => {
    getConfig().then(setConfig).catch((e) => setError(String(e)));
    asrInfo().then(setInfo).catch(() => setInfo(null));
    appPaths().then(setPaths).catch(() => setPaths(null));
  }, []);

  async function openLogs() {
    setLogError("");
    setOpeningLogs(true);
    try {
      await revealLogFolder();
    } catch (e) {
      setLogError(String(e));
    } finally {
      setOpeningLogs(false);
    }
  }

  if (error && !config) {
    return (
      <div className="p-8 text-sm text-red-600">读取配置失败：{error}</div>
    );
  }
  if (!config) {
    return <div className="p-8 text-sm text-slate-400">加载中…</div>;
  }

  const update = <K extends keyof AppConfig>(key: K, value: AppConfig[K]) => {
    setConfig({ ...config, [key]: value });
    setDirty(true);
  };

  async function pickStorageDir() {
    if (!config) return;
    const selected = await open({ directory: true, multiple: false });
    if (typeof selected === "string") update("storage_dir", selected);
  }

  async function handleSave() {
    if (!config) return;
    setError("");
    try {
      await saveConfig(config);
      setDirty(false);
      setSaved(true);
      setTimeout(() => setSaved(false), 1500);
    } catch (e) {
      setError(String(e));
    }
  }

  async function restoreDefaultPrompt() {
    if (!config) return;
    try {
      update("summary_prompt", await summaryPromptDefault());
    } catch (e) {
      setError(String(e));
    }
  }

  // 和 Rust 侧 `resolve_threads` 同一套规则：留两个核，封顶 16。
  const cores = navigator.hardwareConcurrency || 4;
  const maxThreads = Math.max(1, Math.min(cores - 2, 16));

  return (
    <div className="flex h-full flex-col">
      <div className="min-h-0 flex-1 overflow-y-auto">
      <div className="mx-auto max-w-2xl space-y-6 p-8">
        <div>
          <h1 className="text-lg font-semibold text-slate-800">设置</h1>
          <p className="mt-1 text-sm text-slate-500">
            所有配置保存在本机，不上传任何信息
          </p>
        </div>

        {/* 大模型 */}
        <section className="rounded-2xl border border-slate-200 bg-white p-5">
          <h2 className="text-sm font-semibold text-slate-700">大模型服务</h2>
          <p className="mt-1 text-xs text-slate-400">
            只对接 OpenAI 兼容端点；本地部署（Ollama / vLLM）填对应地址即可
          </p>

          <div className="mt-4 space-y-4">
            <Field label="服务类型">
              <select
                value={config.provider}
                onChange={(e) => update("provider", e.target.value as Provider)}
                className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm outline-none focus:border-indigo-400"
              >
                {PROVIDERS.map((p) => (
                  <option key={p.value} value={p.value}>
                    {p.label}
                  </option>
                ))}
              </select>
            </Field>

            <Field label="接口地址（Base URL）">
              <input
                value={config.api_base_url}
                onChange={(e) => update("api_base_url", e.target.value)}
                placeholder="https://api.openai.com/v1"
                className="w-full rounded-lg border border-slate-200 px-3 py-2 font-mono text-sm outline-none focus:border-indigo-400"
              />
              <p className="mt-1.5 text-xs text-slate-400">
                填到 <span className="font-mono">/v1</span> 为止即可，例如{" "}
                <span className="font-mono">https://api.openai.com/v1</span>。
                末尾的 <span className="font-mono">/chat/completions</span> 可带可不带。
              </p>
            </Field>

            <Field label="API Key">
              <input
                type="password"
                value={config.api_key}
                onChange={(e) => update("api_key", e.target.value)}
                placeholder="sk-…"
                className="w-full rounded-lg border border-slate-200 px-3 py-2 font-mono text-sm outline-none focus:border-indigo-400"
              />
            </Field>

            <Field label="模型名">
              <input
                value={config.model_name}
                onChange={(e) => update("model_name", e.target.value)}
                placeholder="gpt-4o-mini"
                className="w-full rounded-lg border border-slate-200 px-3 py-2 font-mono text-sm outline-none focus:border-indigo-400"
              />
            </Field>

            <label className="flex items-center gap-2 text-sm text-slate-600">
              <input
                type="checkbox"
                checked={config.generate_summary}
                onChange={(e) => update("generate_summary", e.target.checked)}
                className="h-4 w-4 rounded border-slate-300 accent-indigo-600"
              />
              转写完成后自动生成会议纪要
            </label>

            {config.generate_summary && !config.api_key.trim() && (
              <p className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-700">
                还没有填 API Key。开着这个开关也不会生成纪要，只会在转写完成后提示你去配置。
              </p>
            )}

            {/* 提示词：默认折叠，需要时展开改 */}
            <details className="group rounded-lg border border-slate-200">
              <summary className="flex cursor-pointer list-none items-center justify-between px-3 py-2 text-xs font-medium text-slate-600 transition-colors hover:bg-slate-50">
                <span>生成纪要的提示词</span>
                <span className="flex items-center gap-1.5 text-slate-400">
                  <span className="text-[11px]">可自定义</span>
                  <svg
                    width="12"
                    height="12"
                    viewBox="0 0 24 24"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="2.5"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                    className="transition-transform group-open:rotate-180"
                  >
                    <path d="m6 9 6 6 6-6" />
                  </svg>
                </span>
              </summary>

              <div className="space-y-2 border-t border-slate-100 p-3">
                <p className="text-xs text-slate-400">
                  生成会议纪要时用这段提示词。转写正文会由程序自动追加在后面，所以不用写占位符。
                  会议较长时会先分段提取要点，再用这段提示词汇总成文。
                </p>
                <textarea
                  value={config.summary_prompt}
                  onChange={(e) => update("summary_prompt", e.target.value)}
                  rows={12}
                  spellCheck={false}
                  className="w-full resize-y rounded-lg border border-slate-200 p-3 font-mono text-xs leading-relaxed outline-none focus:border-indigo-400"
                />
                <div className="flex items-center justify-between gap-3">
                  <span className="text-[11px] text-slate-400">
                    改完点底部的「保存设置」
                  </span>
                  <button
                    type="button"
                    onClick={restoreDefaultPrompt}
                    className="shrink-0 rounded-lg border border-slate-200 px-3 py-1.5 text-xs text-slate-600 transition-colors hover:bg-slate-50"
                  >
                    恢复默认
                  </button>
                </div>
              </div>
            </details>

            {/*
              长文案的处理方式：并发 / 间隔 / 输出上限。
              这三项以前错放在「语音识别」下 —— 它们管的是大模型请求，跟 ASR 无关。
            */}
            <div className="grid grid-cols-2 gap-4">
              <Field label="摘要并发数">
                <input
                  type="number"
                  min={1}
                  max={10}
                  value={config.summary_concurrency}
                  onChange={(e) =>
                    update("summary_concurrency", Number(e.target.value) || 1)
                  }
                  className="w-full rounded-lg border border-slate-200 px-3 py-2 text-sm outline-none focus:border-indigo-400"
                />
              </Field>
              <Field label="请求间隔（毫秒）">
                <input
                  type="number"
                  min={0}
                  step={50}
                  value={config.summary_interval_ms}
                  onChange={(e) =>
                    update("summary_interval_ms", Number(e.target.value) || 0)
                  }
                  className="w-full rounded-lg border border-slate-200 px-3 py-2 text-sm outline-none focus:border-indigo-400"
                />
              </Field>
            </div>

            <Field label="单次输出上限（token）">
              <input
                type="number"
                min={256}
                step={1024}
                value={config.summary_max_tokens}
                onChange={(e) =>
                  update("summary_max_tokens", Number(e.target.value) || 8192)
                }
                className="w-full rounded-lg border border-slate-200 px-3 py-2 text-sm outline-none focus:border-indigo-400"
              />
              <p className="mt-1.5 text-xs text-slate-400">
                每次请求最多让模型输出多少 token，默认 8192。
                会「先想后说」的模型（先输出推理过程再写正文）要留足空间 ——
                太小的话 token 全被推理吃掉、正文为空，会报「模型输出被上限截断」。
                报这个错就调到 16384 或更高（上限以模型为准）。
              </p>
            </Field>
          </div>
        </section>

        {/* 语音识别 */}
        <section className="rounded-2xl border border-slate-200 bg-white p-5">
          <h2 className="text-sm font-semibold text-slate-700">语音识别</h2>
          <p className="mt-1 text-xs text-slate-400">
            SenseVoice int8，本地运行。这里只影响转写时占用多少 CPU。
          </p>

          <div className="mt-4 space-y-4">
            <Field label="CPU 占用">
              <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                {(
                  [
                    { value: 2, title: "省电", note: "风扇最安静" },
                    { value: 4, title: "均衡", note: "默认" },
                    { value: 8, title: "高性能", note: "转写更快" },
                    { value: 0, title: "自动", note: "用满本机" },
                  ] as const
                ).map((preset) => {
                  const active = config.asr_threads === preset.value;
                  const threads = Math.min(
                    preset.value === 0 ? maxThreads : preset.value,
                    maxThreads,
                  );
                  return (
                    <button
                      key={preset.value}
                      type="button"
                      onClick={() => update("asr_threads", preset.value)}
                      aria-pressed={active}
                      className={`rounded-xl border px-3 py-2 text-left transition-colors ${
                        active
                          ? "border-indigo-300 bg-indigo-50 text-indigo-700"
                          : "border-slate-200 text-slate-600 hover:border-indigo-200"
                      }`}
                    >
                      <span className="block text-sm">{preset.title}</span>
                      <span className="block text-[11px] opacity-70">
                        {threads} 线程 · {preset.note}
                      </span>
                    </button>
                  );
                })}
              </div>

              <p className="mt-2 text-xs text-slate-400">
                本机 {cores} 个逻辑核，最多可用 {maxThreads} 个（留两个给界面和录音）。
                线程越多转写越快，CPU 占用也越高；SenseVoice 对线程不敏感，
                4 线程通常只比 16 线程慢 5%~10%。
              </p>
              {cores <= 2 && (
                <p className="mt-1 text-xs text-amber-600">
                  核数太少，所有档位都会自动压到 1 线程。
                </p>
              )}
            </Field>

            {info && (!info.executable_exists || !info.model_exists) && (
              <p className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-700">
                语音识别文件缺失，转写会失败。请重新安装，或检查安装包是否完整。
              </p>
            )}
          </div>
        </section>

        {/* 录音设备 */}
        <section className="rounded-2xl border border-slate-200 bg-white p-5">
          <h2 className="text-sm font-semibold text-slate-700">录音设备</h2>
          <p className="mt-1 text-xs text-slate-400">
            选择用哪个麦克风录音；需要把会议 / 视频里的声音也录进来时，打开系统声音
          </p>
          <div className="mt-4">
            <DevicePicker
              config={config}
              onChange={(patch) => setConfig({ ...config, ...patch })}
            />
          </div>
        </section>

        {/* 数据与日志 */}
        <section className="rounded-2xl border border-slate-200 bg-white p-5">
          <h2 className="text-sm font-semibold text-slate-700">数据与日志</h2>
          <p className="mt-1 text-xs text-slate-400">
            程序不会上传任何内容。会议、配置、日志都在这几个位置，出问题时先看日志
          </p>

          <div className="mt-4 space-y-4">
            <Field label="会议存储目录">
              <div className="flex gap-2">
                <input
                  value={config.storage_dir}
                  onChange={(e) => update("storage_dir", e.target.value)}
                  className="min-w-0 flex-1 rounded-lg border border-slate-200 px-3 py-2 font-mono text-xs outline-none focus:border-indigo-400"
                />
                <button
                  onClick={pickStorageDir}
                  className="shrink-0 rounded-lg border border-slate-200 px-3 py-2 text-xs text-slate-600 transition-colors hover:bg-slate-50"
                >
                  选择
                </button>
              </div>
              <p className="mt-1.5 text-xs text-slate-400">
                每场会议是一个子目录。改了目录后侧栏只显示新目录里的会议（切回去会重新出现）。
              </p>
            </Field>

            <PathRow label="安装目录" value={paths?.install_dir} hint="程序本体与 logs/" />
            <PathRow label="配置目录" value={paths?.config_dir} hint="config.json" />
            <PathRow label="日志目录" value={paths?.log_dir} hint="按天一个文件" />

            <Field label="日志保留天数">
              <input
                type="number"
                min={1}
                max={365}
                value={config.log_retention_days}
                onChange={(e) =>
                  update("log_retention_days", Number(e.target.value) || 1)
                }
                className="w-full rounded-lg border border-slate-200 px-3 py-2 text-sm outline-none focus:border-indigo-400"
              />
              <p className="mt-1.5 text-xs text-slate-400">
                每天一个 <span className="font-mono">robin-YYYY-MM-DD.log</span>，
                超过这个天数的自动删掉。纪要或转写失败时，这里能查到请求地址、状态码和引擎输出。
              </p>
            </Field>

            <div className="flex items-center gap-3">
              <button
                onClick={openLogs}
                disabled={openingLogs}
                className="rounded-lg border border-slate-200 px-3 py-2 text-xs text-slate-600 transition-colors hover:bg-slate-50 disabled:opacity-50"
              >
                {openingLogs ? "打开中…" : "打开日志文件夹"}
              </button>
              {paths?.log_dir && (
                <span className="selectable truncate font-mono text-[11px] text-slate-400">
                  {paths.log_dir}
                </span>
              )}
            </div>
            {logError && (
              <p className="rounded-lg bg-red-50 px-3 py-2 text-xs text-red-600">
                打开日志文件夹失败：{logError}
              </p>
            )}
          </div>
        </section>

      </div>
      </div>

      {/* 固定在底部：设置项很长，保存按钮不该跟着滚走。 */}
      <div className="shrink-0 border-t border-slate-200 bg-white px-8 py-3">
        <div className="mx-auto flex max-w-2xl items-center gap-3">
          {error ? (
            <span className="min-w-0 flex-1 truncate text-xs text-red-600">{error}</span>
          ) : dirty ? (
            <span className="mr-auto text-xs text-amber-600">有未保存的修改</span>
          ) : (
            <span className="mr-auto" />
          )}
          <button
            onClick={handleSave}
            className="rounded-lg bg-indigo-600 px-5 py-2 text-sm font-medium text-white transition-colors hover:bg-indigo-700"
          >
            {saved ? "已保存" : "保存设置"}
          </button>
        </div>
      </div>
    </div>
  );
}

function Field({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <label className="block">
      <span className="mb-1.5 block text-xs font-medium text-slate-500">
        {label}
      </span>
      {children}
    </label>
  );
}

/** 只读的路径展示行：路径要能选中复制，所以不放进 input 里。 */
function PathRow({
  label,
  value,
  hint,
}: {
  label: string;
  value?: string;
  hint?: string;
}) {
  return (
    <div className="rounded-lg border border-slate-100 bg-slate-50 px-3 py-2">
      <div className="flex items-baseline justify-between gap-3">
        <span className="shrink-0 text-xs font-medium text-slate-500">
          {label}
        </span>
        {hint && <span className="shrink-0 text-[11px] text-slate-400">{hint}</span>}
      </div>
      <p className="selectable mt-1 break-all font-mono text-[11px] leading-relaxed text-slate-600">
        {value ?? "—"}
      </p>
    </div>
  );
}
