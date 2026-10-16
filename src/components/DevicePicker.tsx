import { useEffect, useState } from "react";
import { listAudioDevices } from "../lib/api";
import type { AppConfig, AudioDeviceList } from "../lib/types";

interface Props {
  config: AppConfig;
  /** 只提交变更的字段，由调用方决定何时/如何持久化。 */
  onChange: (patch: Partial<AppConfig>) => void;
}

/** 空字符串代表「系统默认设备」，对应后端配置里的 null。 */
const DEFAULT_VALUE = "";

/**
 * 录音设备选择器：麦克风 + 是否录制电脑声音 + 扬声器。
 *
 * 录音页与设置页共用，保证两处显示一致、改一处两边都生效。
 */
export default function DevicePicker({ config, onChange }: Props) {
  const [devices, setDevices] = useState<AudioDeviceList | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    listAudioDevices()
      .then(setDevices)
      .catch((err) => setError(String(err)));
  }, []);

  const inputNames = devices?.inputs.map((device) => device.name) ?? [];
  const outputNames = devices?.outputs.map((device) => device.name) ?? [];

  // 设备被拔掉后配置里可能残留一个不存在的名字，这里补一个提示项。
  const micOptions = withMissing(inputNames, config.mic_device);
  const speakerOptions = withMissing(outputNames, config.system_device);

  return (
    <div className="space-y-4">
      <Field label="麦克风">
        <select
          value={config.mic_device ?? DEFAULT_VALUE}
          onChange={(event) =>
            onChange({ mic_device: event.target.value || null })
          }
          disabled={!devices}
          className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm outline-none focus:border-indigo-400 disabled:bg-slate-50 disabled:text-slate-400"
        >
          <option value={DEFAULT_VALUE}>系统默认设备</option>
          {micOptions.map((name) => (
            <option key={name} value={name}>
              {name}
            </option>
          ))}
        </select>
      </Field>

      <label className="flex items-start gap-2.5 rounded-lg bg-slate-50 px-3 py-2.5">
        <input
          type="checkbox"
          checked={config.capture_system}
          onChange={(event) =>
            onChange({ capture_system: event.target.checked })
          }
          className="mt-0.5 h-4 w-4 shrink-0 rounded border-slate-300 accent-indigo-600"
        />
        <span className="text-sm text-slate-600">
          同时录制电脑播放的声音
          <span className="mt-0.5 block text-xs text-slate-400">
            会议、网课、视频里的声音一并录进来，与麦克风混成一条音轨
          </span>
        </span>
      </label>

      {config.capture_system && (
        <Field label="录制哪个扬声器的声音">
          <select
            value={config.system_device ?? DEFAULT_VALUE}
            onChange={(event) =>
              onChange({ system_device: event.target.value || null })
            }
            disabled={!devices}
            className="w-full rounded-lg border border-slate-200 bg-white px-3 py-2 text-sm outline-none focus:border-indigo-400 disabled:bg-slate-50 disabled:text-slate-400"
          >
            <option value={DEFAULT_VALUE}>系统默认设备</option>
            {speakerOptions.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </Field>
      )}

      {error && (
        <p className="rounded-lg bg-amber-50 px-3 py-2 text-xs text-amber-700">
          读取设备列表失败：{error}
        </p>
      )}
    </div>
  );
}

/** 若配置里的设备名已不在列表中，把它补进选项，避免下拉框显示成默认值。 */
function withMissing(names: string[], current: string | null): string[] {
  if (!current || names.includes(current)) return names;
  return [current, ...names];
}

function Field({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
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
