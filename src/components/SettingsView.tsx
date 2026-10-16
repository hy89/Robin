import { useEffect, useState, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  asrInfo,
  getConfig,
  saveConfig,
  summaryPromptDefault,
} from "../lib/api";
import { backendOptions, CUDA_CAVEAT } from "../lib/asr";
import type { AppConfig, AsrInfo, Provider } from "../lib/types";
import DevicePicker from "./DevicePicker";

const PROVIDERS: { value: Provider; label: string }[] = [
  { value: "OpenAiCompatible", label: "OpenAI 兼容（OpenAI / DeepSeek / Ollama / vLLM…）" },
  { value: "Anthropic", label: "Anthropic" },
];

export default function SettingsView() {
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [info, setInfo] = useState<AsrInfo | null>(null);
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    getConfig().then(setConfig).catch((e) => setError(String(e)));
    asrInfo().then(setInfo).catch(() => setInfo(null));
  }, []);

  if (error && !config) {
    return (
      <div className="p-8 text-sm text-red-600">读取配置失败：{error}</div>
    );
  }
  if (!config) {
    return <div className="p-8 text-sm text-slate-400">加载中…</div>;
  }

  const update = <K extends keyof AppConfig>(key: K, value: AppConfig[K]) =>
    setConfig({ ...config, [key]: value });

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

  return (
    <div className="h-full overflow-y-auto">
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
                    改完记得点下面的「保存设置」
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
          </div>
        </section>

        {/* 语音识别 */}
        <section className="rounded-2xl border border-slate-200 bg-white p-5">
          <h2 className="text-sm font-semibold text-slate-700">语音识别</h2>

          <div className="mt-4 space-y-4">
            <Field label="推理后端">
              <select
                value={config.asr_backend}
                onChange={(e) => update("asr_backend", e.target.value)}
                className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm outline-none focus:border-indigo-400"
              >
                {backendOptions(info?.available_backends).map((b) => (
                  <option key={b.value} value={b.value}>
                    {b.label}
                  </option>
                ))}
              </select>

              <div className="mt-2 space-y-1.5">
                <p className="text-xs text-slate-400">
                  各版本用的是同一个模型（SenseVoiceSmall），差别只在推理引擎 ——
                  换版本不用重新下载模型。
                </p>
                {info?.available_backends.includes("cuda") && (
                  <p className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-700">
                    {CUDA_CAVEAT}
                  </p>
                )}
              </div>
            </Field>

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
            </Field>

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

            {info && (!info.executable_exists || !info.model_exists) && (
              <p className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-700">
                语音识别引擎文件缺失，转写会失败。请重新安装，或检查安装包是否完整。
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

        {error && (
          <p className="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-600">
            {error}
          </p>
        )}

        <div className="flex justify-end">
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
