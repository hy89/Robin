# 知更鸟 / Robin — 从 0 构建的本地会议助手

## 决策记录（重要变更）

| 项 | 决定 |
|---|---|
| 做法 | **从 0 写**，meetily 仅作架构 / UI / 打包参考（不 fork、不套壳） |
| 起点 | 约 960 行已有的 ASR / 摘要 / 配置 / 会话逻辑直接沿用（自研，非 meetily） |
| 前端 | **Vite + React + TypeScript + Tailwind v4** |
| 后端 | **Tauri 2.12 + Rust**（edition 2024） |
| 语言 | **中文优先** UI |
| 模型 | **安装包自带**，不做首次下载 |
| 分发 | **3 个安装包**：CPU / NVIDIA CUDA / 核显 Vulkan |
| LLM | **只对接 OpenAI 兼容端点**（URL + Key + 模型名）；不内置本地大模型 |
| 广告 | 无任何弹窗 / 推广 |
| 平台 | Windows 优先，macOS 后续 |
| 节奏 | 增量构建 |

## 参考仓库

> ⚠️ 本文件是在**原始开发机**上写的，里面出现的绝对路径都指那台机器。
> 换机器后按下面的方式自己取，不要照着绝对路径找。

- **meetily**（UI / 打包 / 架构参考）：<https://github.com/Zackriya-Solutions/meetily>
  —— 需要时 clone 一份即可，不用拷来拷去
- **FunASR 运行时可执行文件**：<https://github.com/modelscope/FunASR/releases>（标签 `runtime-llamacpp-v0.2.6`）
- **GGUF 模型**：<https://huggingface.co/FunAudioLLM/SenseVoiceSmall-GGUF>、<https://huggingface.co/FunAudioLLM/fsmn-vad-GGUF>

---

## 进度（2026-10-13）

| 步骤 | 状态 |
|---|---|
| 0 清理 + 脚手架 | ✅ 完成（Tauri 2.12 + Vite 8 + React 19 + Tailwind v4） |
| 1 移植后端模块 | ✅ 完成（`asr.rs` / `session.rs` / `config.rs` / `summary.rs`，**14 个单测全绿**） |
| 2 Rust 后端接线 | ✅ 完成（`get_config` / `save_config` / `asr_info` / `transcribe_file` + `asr-started`/`asr-finished`/`asr-failed` 事件） |
| 3 中文 UI 骨架 | ✅ 完成（`TitleBar` / `Sidebar` / `RecordView` / `TranscriptView` / `SummaryView` / `SettingsView`，`npm run build` 通过） |
| 4 打包资源与三变体 | ✅ 完成（CPU / Vulkan 安装包已产出；CUDA 缺 exe，脚本已就绪待放入） |
| 5 验收 | ✅ 基本完成（14 单测全绿 + 真实中文语音转写链路跑通 + 2/3 安装包） |
| **M2-1 录音（麦克风）** | ✅ 完成（recorder.rs + 命令/事件 + App 级任务中枢 + 录音 UI；**22 单测全绿**；无头探针实测通过） |
| **M2-2 系统声音（loopback）+ 混音** | ✅ 完成（mix.rs + 双路采集 + loopback 空档补静音 + 设备枚举/选择 + 双电平条；**46 单测全绿**；440Hz 测试音端到端验证通过） |
| **M2-3 系统声音默认打开** | ✅ 完成（`capture_system` 默认 true：`config.rs` 的 serde default + `Default` impl + 前端 `?? true`；老配置无该字段自动取 true） |
| **M3 会议历史** | ✅ 完成（history.rs + SQLite 索引 + 侧栏列表/搜索 + 会议详情页；**74 单测全绿**；真实 4 个 M2 老目录迁移验证通过） |
| **M4 会议纪要** | ✅ 完成（`generate_summary` 命令 + `history::write_summary` + 详情页「生成纪要」按钮 + `summary-progress` 进度；自动生成默认关闭并给未配置提示） |
| **M6 导出** | ✅ 完成（`export_meeting` 命令 + `history::export_markdown` + 详情页「导出」按钮；Markdown 格式） |
| **体验修复（2026-10-14）** | ✅ 完成（见下方「2026-10-14 体验修复」章节） |
| **🔴 事故修复：`no such column: imported`** | ✅ 完成（schema 版本化第一版写错，`DELETE` 应为 `DROP` + 版本号 2→3；92 单测全绿；用户真库已修复验证） |

---

## M2-1 录音（2026-10-13 完成）

### 关键决策

| 项 | 决定 | 备注 |
|---|---|---|
| 混音 | **混成一条轨** | 用户拍板，否决了我「存两条独立轨」的建议（两条轨识别质量更好、白送说话人归属，但转写要跑两遍） |
| 采样率 | **不改**，按设备原生（实测 48kHz） | 重采样交给 FunASR 自带 miniaudio，不引入 resampler |
| 落盘 | **增量写 WAV**（writer 线程 + channel） | 不像旧实现那样全程堆内存 |
| VAD | **不做** | FunASR 自带 FSMN-VAD，不引入第二套模型运行时 |
| 采集线程 | 专属线程持有 `cpal::Stream` | 规避平台 Send 限制 |
| 电平/时长 | 后端 100ms 轮询推 `recording-progress` | 不在采集回调里发事件（回调必须实时） |

### 修复的 bug：切页中断转写

原实现把 `transcribeFile()` 的 Promise 放在 `RecordView` 里，`{view === "record" && <RecordView/>}`
条件渲染导致切页即卸载组件、注销事件监听，任务结果无人接收。

**修法**：新建 `src/lib/session.tsx`（`SessionProvider`），把录音/转写任务提升到 App 根部，
在 `App.tsx` 里包在 `Shell` 外层。视图只读状态。侧栏加了任务状态条，切页也能看到进度。

### 实测数据

| 项 | 结果 |
|---|---|
| `cargo test` | **22 passed**（原 14 + 录音相关 8） |
| 前端 `npm run build` | 通过（JS 260KB / CSS 18.8KB） |
| 设备枚举 | `[0] 耳机(OPPO Enco Air4) F32/16k/1ch`、`[1] 麦克风阵列(Intel 智音) F32/48k/2ch`，默认选 [1] |
| 录音产物 | 48000 Hz / 单声道 / 16 bit WAV，可被 hound 解析 |
| 暂停计时 | 6s 录音含 2s 暂停 → 文件 3.99s，预期 4.00s，**偏差 0.01s** |
| 电平 | 房间安静时 rms≈0.0001（-73 dBFS）；**用户实测：说话时电平条正常跳动** ✅ |

> 无头探针：`cd src-tauri && cargo run --example record_probe -- 6`
> 待验证：切页不中断（需用户实测）

---

## M2-2 系统声音 + 混音（2026-10-13 完成）

### 关键决策（有意偏离 meetily）

| 项 | 决定 | 为什么 |
|---|---|---|
| 混音方式 | **离线混音**（停止后合成），非实时 | 实时混音要处理两路回调节奏不一致；离线简单得多，且无损 |
| 超幅处理 | **软限幅**（分段指数，C1 连续） | meetily 用 `sum/\|sum\|` = 硬削波，产生刺耳谐波失真 |
| 时钟漂移 | **按总长度比校正** | meetily 完全没有漂移校正，录久了会错位 |
| 抽取前低通 | **降采样时加滑动平均** | 采样率不同（44.1k 麦 + 48k 系统声）时不加会混叠 |
| 输出采样率 | **两路中较高者** | 避免把主音轨（麦克风）降采样 |
| 系统声实现 | cpal 用**输出设备**建输入流 | cpal 检测到 `data_flow == eRender` 会自动加 `AUDCLNT_STREAMFLAGS_LOOPBACK` |
| 系统声取格式 | 必须用 `default_output_config()` | 输出设备的 `default_input_config()` 直接返回 `StreamTypeNotSupported` |
| 系统声启动失败 | **整体报错**，不静默降级 | 用户主动开了开关，悄悄只录麦克风会让人误以为录到了 |
| 短轨处理 | 时长差 >2% 视为「提前结束」→ 补静音 | 否则会把短音轨硬拉长（第一版 bug） |

### 模块

| 文件 | 内容 |
|---|---|
| `src-tauri/src/mix.rs`（新） | 软限幅 + 滑动平均低通 + 线性插值重采样（流式、跨块保留状态）+ `mix_tracks`（整段）/ `mix_wav_files`（10s 块流式，内存与时长无关） |
| `src-tauri/src/recorder.rs` | 双路采集（麦克风 + loopback）、`list_audio_devices()`、`RecordingOptions`、按名选设备（找不到退回默认）、每路独立电平 |
| `src-tauri/src/session.rs` | 新增 `microphone.wav` / `system.wav` 中间路径，混音后删除 |
| `src-tauri/src/config.rs` | 新增 `mic_device` / `system_device` / `capture_system`（serde default，老配置兼容） |
| `src-tauri/src/lib.rs` | `list_audio_devices` 命令；`start_recording(options)`；`recording-progress` 改为 `mic_rms`/`mic_peak`/`system_rms`/`system_peak`/`capturing_system` |
| `src/components/DevicePicker.tsx`（新） | 录音页与设置页共用的设备选择器（麦克风 / 系统声开关 / 扬声器） |
| `src/components/RecordView.tsx` | 双电平条（麦克风 + 电脑声音）、可折叠设备区（一行摘要 + 「更改」） |
| `src/lib/session.tsx` | 任务中枢改为持有双路电平；`startRecording(options)` |

### 端到端实测（440Hz 测试音）

方法：无头探针录 8 秒（第 2~5 秒暂停）并开启 `--system`，同时用 PowerShell `SoundPlayer` 播放 14 秒 440Hz 正弦。

| 项 | 结果 |
|---|---|
| 设备 | 麦克风 `麦克风阵列(Intel 智音)` F32/48k/2ch；扬声器 `扬声器(Senary Audio)` F32/48k/2ch |
| **loopback 生效** | 播放期间 `系统声 rms=0.68 peak=0.96`；暂停期间掉到 `0.0000`（说明暂停同时闸住两路）；恢复后回到 0.68 |
| **排除声学串音** | 全程 `麦克风 rms=0.0000` —— 测试音是**经 loopback 数字通路**进来的，不是被麦克风从音箱拾取的（这是关键证据） |
| 混音时长 | 5.02s vs 预期 5.00s（8s − 3s 暂停），**偏差 0.02s** |
| 软限幅生效 | 系统轨 peak 0.96 → 混音后 peak 0.889（理论值 0.874，符合） |
| **频域验证** | Goertzel：440Hz 幅值 `0.10149` vs 2200Hz 对照 `0.00016`，**比值 634×** |
| 单测 | **46 passed / 0 failed**（本表为首次验证时的 40；后续修 loopback 空档又加 6 个） |
| 前端 | `tsc --noEmit` 无错；`npm run build` 通过（JS 264KB / CSS 19.4KB） |

> 无头探针：`cd src-tauri && cargo run --example record_probe -- 8 --system --expect-tone 440`
> 测试音生成：`python scripts/make-tone.py <path> 14 440`

### 第一版 bug（已修）

`with_lengths(in_len, out_len)` 假设「两路都覆盖整个输出时长」，于是把只有 0.05s 的短轨
拉伸到 0.1s，而不是尾部补静音。改为 `track_step()`：时长差 ≤2% 才拉伸（漂移校正），
超出则按标称速率重采样 + 补静音。三个相关单测覆盖。

### 关键发现：WASAPI loopback 在「没有音频在渲染」时完全不投递数据

这是 M2-2 最大的坑，实测确认（`record_probe` 打印两轨时长）：

| 阶段 | 行为 |
|---|---|
| 第一次渲染之前 | **零数据**（不是静音！）—— 系统轨停在 0.00s，麦克风照常走 |
| 有音频在渲染（哪怕是静音内容） | 连续投递，与麦克风锁步 |
| 渲染停止之后 | **又变成零数据** —— 系统轨冻结 |

实测证据：某次录音麦克风走到 30.00s，系统轨在第 15 秒冻结在 14.79s（正好是测试 WAV 播完的时刻）。

**后果**：系统轨比麦克风轨短，且缺失时间在首尾两端（不是散布在中间）。若直接混音，
`track_step` 会按标称速率把系统样本摆在**输出开头**，导致整段错位（实测错位约 11 秒）。

**修法**（两层）：

1. **录制中增量补静音**（`write_loop` 的 `reference` 参数）：麦克风是连续投递的，
   拿它的 `written_samples` 当时间基准，系统轨落后超过 `SYSTEM_PAD_MARGIN_MS`（300ms）
   就补静音。暂停时两轨一起冻结，所以**不需要特判暂停**。
   余量用来区分「真实空档」与「设备缓冲抖动」（正常抖动 0.1s 量级）。
2. **停止后补齐轨长**（`align_track_lengths`）：两路设备在停止时冲刷的缓冲量不同
   （实测差约 0.2s），用 `WavWriter::append` 把短的一路尾部补静音补到等长，
   混音时就不需要任何时间伸缩。

**修复后实测**（16s 录音，第 5 秒起播放 12s 测试音）：

| 项 | 结果 |
|---|---|
| 两轨锁步 | 麦克风 0.99/1.99/…/16.00，系统声 1.04/2.04/…/15.75（恒定领先约 0.05s = loopback 缓冲） |
| 渲染停止后 | 系统轨继续增长（12.95 → 13.89 → 14.82 → 15.75），补静音生效 |
| 输出长度 | **768000 采样 = 精确 16.00s**（修复前 767520 = 15.99s） |
| 位置正确性 | 中段 1 秒 Goertzel 440Hz = `0.50013`、对照 = `0.00001` —— 中段就是满幅测试音，**位置完全正确**（修复前测试音被挤到开头 3 秒，中段是静音，该检查会失败） |
| 单测 | **46 passed / 0 failed**（新增补静音 3 个 + 轨长对齐 3 个） |

> 复现命令：`cargo run --example record_probe -- 16 --system --no-pause --expect-tone 440`
> 同时用 PowerShell `SoundPlayer` 延迟播放测试音（`python scripts/make-tone.py <path> 12 440`）。


### 验收实测（2026-10-13）

| 项 | 结果 |
|---|---|
| `cargo test` | **14 passed / 0 failed** |
| 前端 `npm run build` | 通过（`tsc` 无错，产物 JS 253KB / CSS 16KB） |
| 转写链路 | 自带 exe + 自带模型 → 15.16s 中文语音 → **1 段 SRT**，CPU 3.30s / Vulkan 2.70s |
| SRT 编码 | **UTF-8** + **CRLF**（`od -c` 确认），与 `parse_srt` 的解析假设一致 |
| CPU 版对 `--backend vulkan` | exit=1、stdout 0 字节 → `auto` 回退逻辑安全 |
| 安装包 | CPU `知更鸟_0.1.0_x64-setup.exe` **236.82 MiB**；Vulkan `知更鸟 (Vulkan)_0.1.0_x64-setup.exe` **241.95 MiB** |
| sidecar 落位 | `target/release/llama-funasr-sensevoice.exe`（CPU 1.5MB / Vulkan 52.4MB，随变体切换）✅ |

> 未做：CUDA 安装包（缺 CUDA 构建的 exe）、GUI 手动点击验证（`tauri dev` 需人工操作窗口）。

**已落地文件**：`src/components/*.tsx`、`src/lib/{api,types}.ts`、`scripts/stage-asr.mjs`、`src-tauri/tauri.{,vulkan,cuda}.conf.json`。

---

## M3 会议历史（2026-10-13 完成）

### 用户确认的取舍

| 问题 | 决定 |
|---|---|
| 手动选的音频文件要不要进历史 | **两者都进**（外部录音也归档） |
| 历史操作 | **删除 + 重命名 + 打开文件夹** |
| 侧栏列表 | **顶部搜索框 + 时间倒序列表** |

### 现状缺口（必须先补）

`metadata.json` / `transcript.md` / `summary.md` 三个路径在 `session.rs` 里定义了，但**从来没被写过**。
转写结果只活在 `session.transcript` 这个内存状态里，切页/重启即丢。所以 M3 的第一件事是**落盘**。

### 核心决策

| 项 | 决定 | 为什么 |
|---|---|---|
| 真相源 | **会议目录是真相，SQLite 只是索引** | 用户会在资源管理器里删/移文件夹，`storage_dir` 也可改；索引能自愈 |
| 索引位置 | `app_data_dir()/history.db`（rusqlite 0.40 `bundled`） | 与 `config.json` 同级的应用数据目录 |
| 连接方式 | **每次调用开一个连接**（WAL + `busy_timeout`），不做全局 `Mutex<Connection>` | 流量极低；避免把锁持过 FS 扫描/ASR 全程 |
| 变更检测 | metadata.json 里存 **`updated_at`（RFC3339 纳秒）**，比对它而不是文件 mtime | FAT/exFAT 只有 2s 精度，云同步目录 mtime 会漂 —— 比对内容值才可靠 |
| 写文件 | **tmp + rename 原子写**；顺序 = transcript.md → metadata.json → DB | 崩在中间时 `has_transcript` 不会撒谎 |
| 扫描时机 | 启动时后台扫一次 + 每个写命令之后；**`list_meetings` 只读 DB** | 每次刷侧栏都全量扫太浪费 |
| 扫到目录没了 | **不删行**，列表时用 `is_dir()` 过滤掉 | 网络盘/移动盘临时不可达不该清空历史 |
| 外部音频 | **拷贝进会议目录**（`source.<原扩展名>`），不引用原路径 | 归档要自包含：用户挪走原文件后历史仍然可用；也统一了删除/打开文件夹/算时长 |
| 老会议（M2 遗留） | reconcile 时**补写 metadata.json**（用 hound 读 wav 头拿时长） | 不补文件的话「重命名」无处持久化，每次扫描都要重算 |
| 正文搜索 | 全文存进 DB 的 `transcript_text` 列，`list_meetings(query)` 用 `LIKE` | 用户要搜正文；摘要进 DB 的是派生数据，reconcile 时重建即可 |
| 分段渲染 | 用 `asr::Transcript.segments`（本来就走 IPC），**不再用 JS 正则解 markdown** | `asr.rs` 已经产出结构化分段，只是 TS 类型漏了 |

### 会议目录结构（M3 之后）

```
<storage_dir>/2026-10-13 17-32/          ← 录音：时间戳命名
    recording.wav                        ← 混音后的成品
    metadata.json                        ← 会议清单（真相）
    transcript.md                        ← 转写（M3 落盘）
    summary.md                           ← 纪要（M4）
<storage_dir>/周会录音/                   ← 导入：文件名命名，重名加 -2
    source.mp3                           ← 原音频的副本
    metadata.json  (audio_file="source.mp3", source_audio=原路径)
    transcript.md
```

`metadata.json`：
```json
{
  "title": "2026-10-13 17:32",
  "created_at": "2026-10-13T17:32:04.123+08:00",
  "updated_at": "2026-10-13T18:05:11.902+08:00",
  "duration_secs": 1234.5,
  "audio_file": "recording.wav",
  "source_audio": null,
  "has_transcript": true,
  "has_summary": false
}
```

### 命令表

| 命令 | 作用 |
|---|---|
| `transcribe_meeting(directory)` | 转写该目录里的 `audio_file` → 写 transcript.md + metadata.json → 更新索引 → 返回 `Transcript` |
| `import_audio(audio_path)` | 建目录（文件名命名）+ 拷贝音频 → 转写 → 落盘 → 索引 → 返回 `{directory, transcript}` |
| `list_meetings(query?)` | 纯读 DB，时间倒序；`query` 非空时 `LIKE` 标题 + 正文 |
| `get_meeting(directory)` | 详情：清单 + `segments` + summary markdown |
| `rename_meeting(directory, title)` | 改标题（写 metadata.json + 更新行） |
| `delete_meeting(directory)` | 删目录 + 删行。**护栏**：canonicalize 后必须是 `storage_dir` 的直接子目录，且拒绝符号链接、拒绝等于 `storage_dir` 本身 |
| `reveal_meeting_folder(directory)` | Rust 侧调 `tauri_plugin_opener` 的 `reveal_item_in_dir`（ACL 只管 webview→插件 IPC，Rust 内部调用不受限，**无需改 capabilities**） |

**删除 `transcribe_file`**：录音与导入两条路都走上面两个命令，不再需要「转写但不归档」的入口。

### 落地清单（实际）

**后端**
- `src-tauri/Cargo.toml` — 加 `rusqlite = { version = "0.40.2", features = ["bundled"] }`（bundled 用 `cc` 编译 amalgamation，不引入 dylib，不影响 NSIS/`externalBin`/resources 打包；代价是 release 编译多约 1 分钟）
- `src-tauri/src/history.rs`（新，约 850 行含 21 个单测）— 表结构、`set_db_path()`、`open()`（WAL + busy_timeout）、`reconcile()`、`list(query)`、`get()`、`rename()`、`remove()`、`index_directory()`、`persist_transcript()`、`write_manifest()`/`read_manifest()`（原子写）、`sanitize_folder_name()`、`folder_created_at()`、M2 老目录迁移
- `src-tauri/src/asr.rs` — 加 `pub fn parse_markdown(&str) -> Vec<Segment>`（+3 单测，含与生成端 round-trip）
- `src-tauri/src/session.rs` — 拆出 `create_named()` / `from_directory()`，`create()` 与导入共用（+3 单测）
- `src-tauri/src/lib.rs` — `pub mod history` + 7 个新命令；`setup()` 里 `set_db_path` + 后台线程跑首次 reconcile；`stop_recording` 写清单 + 索引；`transcribe_file` 拆成 `run_asr()` + `transcribe_meeting()` + `import_audio()`；删掉 `transcribe_file`
- `src-tauri/capabilities/default.json` — 加 `dialog:allow-confirm`（⚠️ `dialog:default` **只含** `allow-message` / `allow-save` / `allow-open`，不含 `allow-ask` / `allow-confirm`，删除确认框会被 ACL 拒掉）
- `src-tauri/examples/history_probe.rs`（新）— 无头历史自检探针

**前端**
- `src/lib/types.ts` — `Transcript` 补 `segments`；新增 `MeetingSummary` / `MeetingDetail` / `ImportOutcome` / `TranscriptSegment`
- `src/lib/api.ts` — 7 个新 invoke
- `src/lib/format.ts`（新）— `formatDuration` / `formatDateTime` / `formatMeetingTime`（顺手消掉了 3 处重复的 `formatDuration`）
- `src/lib/session.tsx` — `importAudio()`、`historyVersion`、`refreshHistory()`；`stopRecording` 改走 `transcribeMeeting`
- `src/components/Sidebar.tsx` — 搜索框（250ms 防抖）+ 会议列表（标题 / 时间 / 时长 / 纪要标记 / 未转写标记），替换死占位
- `src/components/MeetingDetailView.tsx`（新）— 行内改名、打开文件夹、删除（`plugin-dialog` 的 `confirm()` 二次确认）、转写/纪要 tab、重新转写
- `src/components/TranscriptSegments.tsx`（新）— 从 `TranscriptView` 抽出的分段渲染，两处共用
- `src/components/TranscriptView.tsx` — 改用 `segments`，删掉 `parseSegments` 正则
- `src/components/RecordView.tsx` — 「选择一个已有的音频文件」改走 `importAudio`
- `src/App.tsx` — `View` 加 `"meeting"`，加 `selectedMeeting` 状态

**单测（history.rs / asr.rs）**
- 清单读写 round-trip；原子写不留 tmp 残留
- reconcile：新增 / `updated_at` 变化才更新 / 无清单但有可解析 wav → 迁移补清单 / 目录消失不删行
- `list` 时间倒序；`query` 命中标题、命中正文、不命中
- `rename` 落盘 + 更新行
- `remove` 拒绝 `storage_dir` 外路径、拒绝符号链接
- `sanitize_folder_name` 去掉 Windows 非法字符 / 超长截断 / 空名回退
- `asr::parse_markdown` 与 markdown 生成端 round-trip

### 验收

1. `cargo test --lib` 全绿（46 + 新增）
2. `npm run build` 通过（`tsc --noEmit` 无错）
3. `npm run build:exe` 后用 `grep -qa "index-"` 确认前端已内嵌
4. 手动：录一段 → 停止 → 侧栏出现该会议 → 点开看转写 → 改名 → 打开文件夹 → 删除
5. 手动：导入一个外部音频 → 侧栏出现 → 详情页正常
6. 手动：搜索关键词能命中（标题命中 + 正文命中各一次）

### 实测（2026-10-13）

| 项 | 结果 |
|---|---|
| `cargo test --lib` | **74 passed / 0 failed**（原 46 + asr 3 + session 3 + history 21 + 其他） |
| 编译告警 | **0 warning**（`cargo build --lib`） |
| 前端 | `tsc --noEmit` 无错；`npm run build` 通过（JS 273.5KB / CSS 20.6KB） |
| exe | `npm run build:exe` 通过；`grep -qa "index-"` → **已内嵌前端 ✅** |
| **M2 老目录迁移** | 对真实的 `%APPDATA%\com.robin.desktop\Meetings`（4 个 M2 录音）跑 `history_probe`：**4 场全部识别**，时长从 wav 头读出 15.1s / 57.5s / 10.5s / 38.3s，`created_at` 从目录名解析出 `2026-10-13T18:20:00.000+08:00`，并补写了 `metadata.json` |
| 排序 | 18-20 → 18-18 → 17-24 → 17-18，时间倒序正确 |
| 搜索 | `18-20` 命中 1 场（标题），`zzz` 命中 0 场 |
| 无头探针 | `cargo run --example history_probe -- "<存储目录>" [db 路径] [搜索词]`（默认临时库，不碰应用真库） |

### 实施中改掉的两处设计

| 原计划 | 改成 | 为什么 |
|---|---|---|
| `start_recording` 里就写清单 | **`stop_recording` 落盘成功后才写** | 清单 = 「这场会议成立」的标志。启动失败或中途崩溃的目录没有清单，就不会在历史里冒出一场没有音频的假会议 |
| 清单里存 `has_transcript` / `has_summary` | **由磁盘上文件是否存在决定** | 写文件与写清单之间崩掉时，存下来的字段会撒谎 |

### 已知限制（M3 不做）

- 纪要 tab 在 M4 之前是占位
- 换 `storage_dir` 后，旧目录的会议不再显示（切回去会重新出现）
- 导入大文件时拷贝没有进度条，只有「正在导入…」
- 在资源管理器里**手工新建**的会议目录要重启应用才会进索引（写命令后会增量索引，但不做文件系统监听）

---

## 里程碑 1（本次）：骨架 + 打包跑通

**验收标准**：三套安装包能生成 → 装完能启动 → 能跑通一次「音频文件 → FunASR 转写 → 界面显示」。

不做：录音、会议历史、LLM 摘要（留 M2-M4）。但要把它们的模块位置预留好。

---

## 技术选型（已核实版本，2026-10-13）

| 组件 | 版本 | 备注 |
|---|---|---|
| `tauri` crate | 2.12.3 | 需 Rust ≥1.90（本机 1.99 ✅）、edition 2024 |
| `@tauri-apps/cli` | 2.12.2 | |
| `@tauri-apps/api` | 2.12.3 | |
| `create-tauri-app` | 4.7.5 | 脚手架 |
| `vite` | 8.x | 需 Node ≥20.19（本机 v25 ✅） |
| `tailwindcss` | 4.x | 用 `@tailwindcss/vite`，**无需** tailwind.config.js / postcss |
| `rusqlite` | 0.40 `bundled` | M3 用 |
| `cpal` | 0.16（沿用） | M2 用；Windows loopback 已验证可行 |

---

## 模块取舍（自研 vs 借 meetily）— 2026-10-13 决策

**原则：不照搬谁，而是分模块取优。**

| 模块 | 做法 |
|---|---|
| ASR 调用 + SRT 解析 | 自研：`Command` 直接调 FunASR 子进程 + 自己解 SRT（meetily 是进程内 whisper-rs/ONNX，用不上） |
| 模型生命周期 / 进度 / 取消 | 借 meetily 的**结构**（trait + 事件），不搬代码 |
| 摘要提示词 + 分块并发 | 自研（map-reduce 分块 + 并发限速） |
| 摘要**模板机制**（JSON 驱动） | 借 meetily 的**思路**：提示词改为 JSON 模板，不硬编码三段 |
| 配置存储 | 自研：单 JSON 文件（meetily 散在 SQLite+API 多层，是迁就它自己的 DB） |
| **录音 / 混音 / VAD** | **参考 meetily 的设计重写**（它这块明显更好）：环形缓冲 + RMS ducking + 削波保护 + VAD |
| 会议历史存储 | 借 meetily 的**设计**：SQLite 建表；用 `rusqlite` 精简实现，不用它的 sqlx + repository 分层 |

**为什么不全盘照搬 meetily**：它的成熟度集中在「音频管线 / 存储 / 模板」三块，这三块学设计即可；而它的 ASR 引擎（300KB）是进程内推理，与我们的子进程方案不兼容，是纯负担。照搬 = 把 8 万行项目的复杂度一起搬进来，违背「不要花里胡哨」。

## 目录结构

```
Robin/
├── package.json
├── vite.config.ts              # react + tailwind 插件；server.watch.ignored = ["**/src-tauri/**"]
├── tsconfig.json
├── index.html
├── src/                        # ── React 前端 ──
│   ├── main.tsx
│   ├── App.tsx                 # 路由/视图切换
│   ├── index.css               # @import "tailwindcss";
│   ├── components/
│   │   ├── TitleBar.tsx        # 自定义标题栏（中文，可拖拽）
│   │   ├── Sidebar.tsx         # 会议列表（M3 填充）
│   │   ├── RecordView.tsx      # 录音主界面（M2 填充）
│   │   ├── TranscriptView.tsx  # 转写文本 + 时间轴
│   │   ├── SummaryView.tsx     # 摘要（M4 填充）
│   │   └── SettingsView.tsx    # 设置：LLM 端点 / 后端 / 存储目录
│   ├── lib/
│   │   ├── api.ts              # invoke 封装
│   │   └── types.ts            # 与 Rust 对齐的类型
│   └── hooks/
│       └── useProgress.ts      # 监听 Rust 事件
└── src-tauri/
    ├── Cargo.toml
    ├── build.rs                # tauri_build::build()
    ├── tauri.conf.json         # 基准配置（CPU 版）
    ├── tauri.cuda.conf.json    # 变体覆盖
    ├── tauri.vulkan.conf.json  # 变体覆盖
    ├── capabilities/default.json
    ├── icons/                  # 脚手架自带默认图标（M5 换成自己的）
    ├── binaries/               # ← staging 产物（gitignore）
    │   └── llama-funasr-sensevoice-<triple>.exe
    ├── resources/              # ← staging 产物（gitignore）
    │   └── models/
    │       ├── sensevoice-small-q8.gguf   # 254MB
    │       └── fsmn-vad.gguf              # 1.7MB
    └── src/
        ├── main.rs             # 薄壳：app_lib::run()
        ├── lib.rs              # 命令注册 + setup + 状态
        ├── config.rs           # 设置（JSON，路径改为 resource_dir）
        ├── asr.rs              # ★ 移植：FunASR 调用 + SRT 解析
        ├── session.rs          # ★ 移植：会议目录布局
        ├── recorder.rs         # M2：参考 meetily 设计**重写**（环形缓冲+ducking+VAD），不移植
        ├── mix.rs              # M2：离线混音（软限幅 + 低通重采样 + 漂移校正）
        ├── summary.rs          # ★ 移植（M4 接线）：LLM map-reduce
        └── history.rs          # M3：会议清单 + SQLite 索引（目录是真相，索引可重建）
```

---

## 步骤

### 步骤 0：清理 + 脚手架

1. **删除**原先那个 meetily fork 目录（93MB，已决定不魔改）
   - 另存一份 meetily 源码作参考（不在本仓库内）
2. 脚手架：
   ```bash
   npm create tauri-app@latest Robin -- --template react-ts --manager npm -y
   ```
   → 得到标准 Tauri 2 结构（含 `build.rs`、`capabilities/`、**默认图标**）
3. 加 Tailwind v4：
   ```bash
   cd Robin && npm install
   npm install tailwindcss @tailwindcss/vite
   ```
   - `vite.config.ts` 加 `tailwindcss()` 插件 + `server.watch.ignored = ["**/src-tauri/**"]`
   - `src/index.css` 写 `@import "tailwindcss";`
4. 验证：`npm run tauri dev` 能弹出默认窗口

### 步骤 1：移植后端模块（纯逻辑，无 UI 耦合）

把已有的这几块逻辑搬过来并适配：

| 源文件 | 目标 | 改动 |
|---|---|---|
| `asr.rs` (273行) | `src-tauri/src/asr.rs` | **几乎原样**。`Backend` 枚举、`parse_srt`、`hide_console_window` 全部保留；4 个单测一起搬 |
| `session.rs` (63行) | `src-tauri/src/session.rs` | 原样；2 个单测一起搬 |
| `config.rs` (162行) | `src-tauri/src/config.rs` | `exe_root()` 改为 `app.path().resource_dir()`；`config_path()` 改用 Tauri 的 app_config_dir |
| `summary.rs` (375行) | `src-tauri/src/summary.rs` | 原样搬（M4 才接线）；5 个单测一起搬 |

> 移植时**保留单元测试** —— 这是验证移植正确性最快的手段（`cargo test`）。

### 步骤 2：Rust 后端接线

`src-tauri/src/lib.rs`：
- 模块声明 + `run()` 函数
- `setup()` 里初始化 config 路径、解析资源路径
- 注册命令（M1 最小集）：
  - `get_config` / `save_config`
  - `transcribe_file(path) -> Transcript`（调 `asr::AsrRunner`）
  - `open_meeting_folder(path)`
  - `get_asr_backend_info()` → 返回当前打包的是哪个后端
- 事件：`transcribe-progress { stage, percent }`

### 步骤 3：中文 UI 骨架

| 组件 | M1 内容 |
|---|---|
| `TitleBar` | 自定义标题栏：应用名「知更鸟」+ 最小化/最大化/关闭（`getCurrentWindow()`） |
| `Sidebar` | 会议列表占位（M3 接 db） |
| `RecordView` | 大按钮占位 + 「选择音频文件转写」入口（M1 用它验证链路） |
| `TranscriptView` | 渲染 `parse_srt` 产出的分段 markdown |
| `SummaryView` | 占位 |
| `SettingsView` | LLM 端点（URL/Key/模型名）+ 存储目录 + 后端信息 |

风格：参考 meetily 的观感（浅色、卡片、圆角），但**更精简**——不要 BlockNote/Tiptap 富文本编辑器，摘要用简单 Markdown 渲染即可。

### 步骤 4：打包资源与三变体 ✅ 已实现

**关键发现（2026-10-13）**：本地 FunASR 运行时目录里其实有**两个** SenseVoice 构建：

| 文件 | 体积 | 构建 | 对应安装包 |
|---|---|---|---|
| `llama-funasr-sensevoice.exe` | 1.5 MB | 纯 CPU（默认后端） | **CPU** |
| `llama-funasr-sensevoice-gpu.exe` | 52 MB | Vulkan（`-DGGML_VULKAN=ON`） | **核显 / GPU**（`--backend vulkan`） |
| （缺） | — | CUDA（`-DGGML_CUDA=ON`） | **CUDA**：需自行构建或下载官方 windows-x64-cuda 包 |

「每个安装包只带一个 exe」与现状吻合：staging 脚本按变体挑一个放进 `binaries/`，
运行时由 `asr_backend` 配置决定是否传 `--backend`。

1. **Staging 脚本** `scripts/stage-asr.mjs <cpu|vulkan|cuda>`（已实现）：
   - 按变体挑候选 exe → `src-tauri/binaries/llama-funasr-sensevoice-<triple>[.exe]`（每次先清空 `binaries/`）
   - 从本地资源目录拷 `sensevoice-small-q8.gguf`(242MB) + `fsmn-vad.gguf`(1.6MB) → `src-tauri/resources/models/`
   - triple 由 `rustc -vV` 的 `host:` 行得到；源目录可用环境变量 `ROBIN_SRC` 覆盖
2. **`tauri.conf.json`**（基准 = CPU 版）：
   ```jsonc
   "productName": "知更鸟",
   "identifier": "com.robin.app",
   "bundle": {
     "active": true,
     "targets": ["nsis"],                    // macOS 上加 "dmg"
     "externalBin": ["binaries/llama-funasr-sensevoice"],
     "resources": { "resources/models/*": "models/" }
   }
   ```
   > ⚠️ `externalBin` 要求文件名带 `-<target-triple>` 后缀
3. **变体覆盖** `tauri.cuda.conf.json` / `tauri.vulkan.conf.json`：
   ```jsonc
   { "productName": "知更鸟 (CUDA)", "identifier": "com.robin.app.cuda" }
   ```
   > ⚠️ `--config` 合并时**数组是整体替换**，不是追加 —— 覆盖文件里若要改 `externalBin`/`resources` 必须写全
   > 关键：三个变体共用同一个 `binaries/llama-funasr-sensevoice-<triple>.exe` 路径，由 staging 脚本决定放哪个 exe 进去
4. **构建**（npm 脚本已就位）：
   ```bash
   npm run build:cpu      # 基准配置
   npm run build:vulkan   # tauri build --config src-tauri/tauri.vulkan.conf.json
   npm run build:cuda     # tauri build --config src-tauri/tauri.cuda.conf.json
   ```
   > ⚠️ **踩坑（2026-10-13）**：`--config` 必须由 `tauri` 直接接收。写成
   > `npm run tauri build -- --config <path>` 会被 npm 的 `--` 转发破坏，CLI 会把路径当成内联 TOML 解析并报
   > `failed to parse value from --config argument ... as a dotted key expression`。
   > 正确写法是脚本里直接调 `tauri build --config src-tauri/tauri.<variant>.conf.json`（npm 会把 `node_modules/.bin` 加入 PATH）。
   > 用绝对路径亦可。另：`--config` 只改标量（productName/identifier），避免触发「数组合并整体替换」陷阱。
5. **运行时解析**：`config.rs` 以 `resource_dir()` 为根，解析 `llama-funasr-sensevoice.exe`
   （externalBin 安装后落在主程序同目录）与 `models/*.gguf`。
   > ⚠️ macOS 上 externalBin 落在 `Contents/MacOS/`，而 `resource_dir()` 是 `Contents/Resources/` —— M5 需改用 `BaseDirectory::Resource` 或运行时 chmod +x 后定位
   > 用 `std::process::Command` + `CREATE_NO_WINDOW` 直接调子进程，**不用** tauri-plugin-shell —— 免去 sidecar ACL 与 triple staging 的复杂度

### 步骤 5：验收

1. `cargo test` 通过（移植过来的 11 个单测）
2. `npm run tauri dev` 启动，选一个音频文件 → 转写 → 界面显示分段文本
3. 三个变体各出一次安装包，记录体积
4. 装一次 CPU 版，确认能启动 + 转写

---

## 风险与对策

| 风险 | 对策 |
|---|---|
| 安装包 ~350-420MB（模型 254MB） | 用户明确要自带模型，接受；NSIS 上限 2GB，安全 |
| `externalBin` triple 后缀 | staging 脚本用 `rustc --print host-tuple` 自动取名 |
| `--config` 数组合并陷阱 | 覆盖文件里数组写全；本方案覆盖文件只改标量，天然规避 |
| `--config` 转发陷阱 | 直接 `tauri build --config <path>`，不要经 `npm run tauri -- ...` 转发（已验证） |
| identifier 以 `.app` 结尾 | 已从 `com.robin.app` 改为 `com.robin.desktop`（`.app` 与 macOS bundle 扩展名冲突，CLI 会告警） |
| **裸 `cargo build --release` 产出假 exe** | 必须带 `--features custom-protocol`；已加 `npm run build:exe` 脚本（详见下方踩坑） |
| 中文文件名/路径 | Rust 侧统一用 `PathBuf`，前端传字符串；注意 Windows 编码 |
| macOS 系统音频 | **M1 不做**；后续评估 `screencapturekit 11`（需 Xcode）或 cpal 0.17+（macOS 14.6+） |
| macOS 无法在本机测试 | Windows 先跑通；macOS 打包需在 Mac 上验证 |
| Tauri 2.12 需 edition 2024 | 脚手架会自动生成正确的 Cargo.toml |

### ⚠️ 踩坑（2026-10-13）：裸 `cargo build --release` 产出「假」exe

用户双击 `target/release/robin.exe` 报 **ERR_CONNECTION_REFUSED / localhost 拒绝连接**。

**原因**：`src-tauri/Cargo.toml` 原本**没有 `[features]` 段**，`custom-protocol` 这个 feature 不存在。
`tauri-build::is_dev()` 读 `DEP_TAURI_DEV`，当 `tauri` crate **不带 `custom-protocol`** 编译时为 true；
此时 `tauri::generate_context!` **不内嵌前端资源**，运行期改用 `build.devUrl` = `http://localhost:1420`
→ 没有 dev server 就是连接被拒。

`tauri build` 会自动带上这个 feature，所以之前打的包是对的；是我这轮用裸
`cargo build --release` 把好 exe 覆盖掉了（同名同路径，用户完全看不出来）。

**修法**：
1. `Cargo.toml` 补上标准 feature：`custom-protocol = ["tauri/custom-protocol"]`（**不设为 default**，
   否则 `tauri dev` 也会走生产模式，会把开发流程搞坏）。
2. `package.json` 加 `build:exe` 脚本：
   `npm run build && cargo build --release --manifest-path src-tauri/Cargo.toml --features custom-protocol`

**怎么一眼判断 exe 是哪种**（无需启动 GUI）：

```bash
cd src-tauri && grep -qa "index-" target/release/robin.exe && echo "已内嵌前端 ✅" || echo "dev 模式，坏的 ❌"
```

- 内嵌成功时能搜到资源**文件名**（`index-D0TKZdVI` / `index-8lPJPhwr` / `index.html`）；
  资源**内容**搜不到是正常的 —— Tauri 默认开 `compression`，资源被 brotli 压过（`rounded-2xl`、`flex-col` 都搜不到）。
- 二进制里**一定**能搜到 `localhost:1420`，那是内嵌 config 结构体里的 `devUrl` 字段**值**
  （实测上下文：`com.robin.desktop` + `http://localhost:1420/` + 图标路径 + `binaries/llama-funasr-sensevoice`），
  生产构建同样有，**不代表**会去连。`devUrl` 这个 **key** 搜不到，是因为 Rust 结构体字段名不落进字符串表。

---

## 2026-10-14 体验修复 + M4 + M6

用户报了一批问题，逐条处理（含两条我判断后否掉的）。

### 逐条结果

| 用户反馈 | 处理 |
|---|---|
| 左下角「转写完成」一直在转圈、还是紫色 | `Sidebar.JobStatus` 原来只要不是 live/error 就渲染 spinner，`done` 也转。改成 `done` → 绿底 + 对勾 + 绿字，并做成可点击直接进该会议详情。顺带修了 spinner 尺寸（`h-2 w-2` 配 `border-2` 是坏的） |
| m4s 改名成 mp3 后转写失败 | 见下方「音频容器识别」，新增 `audio.rs`，MP4/M4A 自动解码 |
| 会议历史要能看出是录音还是导入 | 索引表加 `imported` 列，侧栏与详情页都显示来源标签 |
| 顶部「转写文本」「会议纪要」两个模块是否有意义 | **判断：删掉**（理由见下） |
| 详情页纪要 tab 的按钮是「重新转写」 | 拆成两个 tab 各自的动作：转写 tab → 重新转写；纪要 tab → 生成纪要 / 重新生成 |
| 自动生成纪要默认关闭、未配置要提示 | `config.rs` 的 `generate_summary` 加 serde default 且默认 false；设置页给警告；转写流程里未配置只提示不报错 |
| 会议历史改名不明显 | 换成常显的铅笔图标按钮，hover 变 indigo |
| 启动后会议历史直接报错 `no such column: imported` | schema 版本化写错（`DELETE` 只清行不改列，且坏版本已把版本号写成 2）。改成先判版本再 `DROP TABLE`，版本号 2→3 让坏库再重建一次；见下方「🔴 事故」 |

### 「转写文本 / 会议纪要」为什么删掉

这两个顶层导航项是冗余的：

- **转写文本**只显示内存里**最后一次**任务的结果 —— 切页或重启就没了，和会议历史里的会议完全脱节；
  同一场会议的转写有两份来源（内存一份、磁盘一份），必然不一致。
- **会议纪要**在 M4 之前是个死占位，点进去只有一句「将在后续版本接入」。

结论：**会议内容属于「某一场会议」，就该只有一个入口** —— 会议详情页。
删掉这两个 View 与组件，`App.tsx` 只剩 `record / settings / meeting` 三种视图；
侧栏顶部改成「录音与转写」（新录音入口），任务状态条在完成后可点击直达该会议。
`session.tsx` 里也把 `transcript` / `fileName` 换成 `meetingDirectory`（详情页自己从磁盘读）。

### 音频容器识别（`audio.rs`）

FunASR 自带的解码器**只认 wav / mp3 / flac**，而用户手上常是别的容器，扩展名还常被改错。
新增 `src-tauri/src/audio.rs`，**只按魔数判断真实容器**，不看扩展名：

| 真实容器 | 处理 |
|---|---|
| WAV / MP3 / FLAC | 原样交给 FunASR；导入时落盘扩展名改成真实的 |
| MP4 / M4A / M4S / MOV（ISO BMFF） | symphonia 解成临时 WAV（`Drop` 时删） |
| Ogg / 裸 AAC(ADTS) | 明确报错，说明真实格式 + 需要先转码 |
| 认不出来 | 不拦，交给 FunASR 自己试（宁可它报错，也不要误杀能读的文件） |

依赖：`symphonia = { version = "0.6", default-features = false, features = ["isomp4", "aac", "pcm"] }`，
纯 Rust，不影响 NSIS / `externalBin` 打包。

**踩到的坑：用户那个文件是 HE-AAC（显式 SBR），symphonia 直接拒收**（`aac too complex`）。
实测确认：`ftyp isom` + `moov` + `sidx` + 重复 `moof`/`mdat`（分片 MP4），
ASC = `2b920800` → AOT=5、核心 22050Hz、扩展 44100Hz。

处理办法 `aac_lc_downgrade()`：HE-AAC 的载荷本来就是「**半采样率的 AAC-LC 核心** + SBR 高频重建」，
把 ASC 的对象类型从 5 改回核心层的类型、丢掉扩展字段，解码器就能解出核心层。
只在这个前提下才降级，否则返回 `None` 不猜：

- 必须是显式 SBR（AOT=5）
- **扩展采样率必须正好是核心的 2 倍**（SBR 的定义），对不上说明理解有误

验证：解出来 **1044.71 秒**，和容器 `mvhd` 声明的 **1044.71 秒**完全一致
（采样率猜错的话会是 522s 或 2089s）。降级后 22050Hz，语音转写够用。

### M4 会议纪要接线

- `history::write_summary()`：先写 `summary.md` 再刷清单 `updated_at`（顺序同 `persist_transcript`）
- `generate_summary` 命令：读转写正文 → `SummaryClient`（map-reduce）→ 落盘 → 重建索引；
  每完成一块发 `summary-progress`，详情页据此显示「分段提取要点 3/8」
- `summary.rs` 去掉了 `#![allow(dead_code)]` 和没人用的 `generate()` 包装

### M6 导出

`export_meeting(directory, target)` + `history::export_markdown()`：标题 + 元信息 + 纪要 + 转写全文。
没生成纪要就不写那一节。前端用 `dialog.save()` 拿路径（`dialog:default` 已含 `allow-save`）。
只做 Markdown —— PDF 要再引一个库，收益不明显。

### 顺带改掉的

- **索引 schema 版本化**：`PRAGMA user_version` + 版本不符就删表重建。
  索引本来就是可重建的派生数据，比写一串 `ALTER TABLE` 迁移干净。
  ⚠️ **第一版这里写错了，见下节**。
- **anyhow 错误链**：命令里统一 `format!("{error:#}")` 而不是 `to_string()`，
  否则用户只能看到最外层那句话（用户之前抱怨「转写失败」看不到细节就是这个原因）。

### 🔴 事故：schema 版本化第一版把用户的库搞坏了

**现象**：用户启动后会议历史直接报错
`no such column: imported in SELECT ... FROM meetings ...`。

**根因（两层，缺一不可）**：

1. `open()` 里先 `CREATE TABLE IF NOT EXISTS`，再判断版本。老库的表已经存在，
   `IF NOT EXISTS` 直接跳过 → **表结构没变**。随后版本不符时执行的是
   `DELETE FROM meetings` —— 它**只清行、不改列**。于是"版本号说是新结构、
   表其实还是旧的"这个自相矛盾的状态被**固化**了。
2. 更阴的是：坏版本**已经把 `user_version` 写成 2 了**。所以只把 `DELETE` 改成
   `DROP TABLE` 也救不了这批库 —— `2 != 2` 为假，重建根本不会触发。

**修复**：

- 调整顺序：**先判版本、再建表**；版本不符时 `DROP TABLE IF EXISTS meetings`（而不是 DELETE）。
- `SCHEMA_VERSION` 2 → **3**。v3 存在的唯一意义就是让那批已经被写成 v2 的坏库再重建一次。
- 加测试 `a_database_stamped_with_the_broken_v2_is_rebuilt_too`：
  复刻"结构是 v1、版本号已经是 2"的坏库，断言 `list()` 能跑通。
- 原有测试 `a_stale_index_is_rebuilt_when_the_schema_version_changes` **漏了这个 bug**：
  它只断言了行数（DELETE 后照样是 0）和版本号，**从没碰过新列**。
  已补上 `history.list(None)` 这一句 —— 它 SELECT 了 `imported`，缺列就会炸。
  验证方式：把 `DROP` 临时改回 `DELETE`，测试立刻失败（`SQL logic error`），改回来就过。

**实机验证**（拿用户真库的副本跑 `history_probe`）：

```
修复前：user_version = 2，columns 里没有 imported，rows = 0   ← 正是报错状态
修复后：user_version = 3，imported 列就位，rows = 10
        imported 分布 (0, 5) / (1, 5)  ← 5 条录音 + 5 条导入，来源标签正确
```

10 场会议全部从磁盘 reconcile 回来，**没有任何数据丢失** —— 因为目录才是真相，库只是索引。

### 验收

- `cargo test --lib`：**92 passed / 0 failed**（74 → 91 → 92，新增 audio 12 + history 6）
- 编译告警：0
- `npx tsc --noEmit`：无错
- `npm run build:exe` + `grep -qa "index-"`：前端已内嵌
- 真实数据：`decode_probe` 解开用户那个 HE-AAC 的 m4s，时长与容器声明一致
- 真实数据：`history_probe` 修好用户的坏库，10 场会议全部回来

---

## 后续里程碑（本次不做）

| 里程碑 | 内容 |
|---|---|
| **M2** | 录音：cpal 麦克风 + Windows WASAPI loopback。⚠️ **参考 meetily 的 `audio/pipeline.rs` 设计重写**（环形缓冲混音 + RMS ducking + 削波保护 + VAD），**不移植** `recorder.rs`（其简单平均混音无增益/漂移处理） |
| **M3** | 会议历史：`rusqlite`（bundled）建表；侧栏列表 + 搜索；会议详情页 —— 🚧 **本次实施**，详见上方 M3 章节 |
| **M4** | LLM 摘要：接 `summary.rs`，设置页填 OpenAI 兼容端点，流式/分段进度 —— ✅ **已完成** |
| **M5** | macOS 支持（打包 + 系统音频方案）+ 自定义图标/品牌 —— ⛔ 需要在 macOS 上做，Windows 环境无法验证 |
| **M6** | 导出（Markdown / PDF）、可选说话人分离 —— Markdown 导出 ✅ 完成；PDF 与说话人分离未做 |

---

## 关键参考

| 用途 | 位置 |
|---|---|
| meetily UI 参考 | meetily 仓库 `frontend/src/components/` |
| meetily 打包参考 | meetily 仓库 `frontend/src-tauri/tauri.conf.json` |
| meetily 命令/事件模式 | meetily 仓库 `frontend/src-tauri/src/lib.rs` |
| FunASR 可执行文件 | <https://github.com/modelscope/FunASR/releases>（标签 `runtime-llamacpp-v0.2.6`） |
| GGUF 模型 | <https://huggingface.co/FunAudioLLM>（SenseVoiceSmall-GGUF / fsmn-vad-GGUF） |

---

## 2026-10-14 追问：CUDA 变体 / macOS 移植调研

### 设置页去掉路径展示

「语音识别」区块原来把 `可执行文件` / `模型文件` 的**绝对路径**直接摊在界面上，对用户没有意义。
改成：**正常时不显示任何东西**，只有引擎文件缺失时才出一行琥珀色警告
（「语音识别引擎文件缺失，转写会失败」）—— 保留了"没装好"的早期预警，但不再暴露路径。

### CUDA 变体：本地没有，但能直接下

本地 FunASR 运行时目录里只有两个：CPU（1.5 MB）和 Vulkan（`-gpu.exe`，50 MB）。
**当前打进 app 的是 CPU 那个**（`binaries/…-x86_64-pc-windows-msvc.exe` = 1,561,600 字节，与 CPU 版完全一致），
这也解释了用户之前错误信息里的「（CPU）」。

上游发布页：`github.com/modelscope/FunASR/releases`，标签 `runtime-llamacpp-v0.2.6`。

| 资产 | 大小 | 说明 |
|---|---|---|
| `funasr-llamacpp-windows-x64-cuda.zip` | 393 MB | CUDA arch **86** —— GTX 10 系 ~ RTX 40 系等绝大多数 N 卡 |
| `funasr-llamacpp-windows-x64-cuda-blackwell.zip` | 394 MB | CUDA arch **120**（`sm_120`）—— 仅 RTX 50 系 / Blackwell |

⚠️ **已知缺口**（**已于 2026-10-15 修复，见文末**）：CUDA 包里除了 exe 还带 `cublas64_13.dll` / `cublasLt64_13.dll`，
必须和 exe 放同一目录。而 `scripts/stage-asr.mjs` **只拷 exe、不拷 DLL**，
所以现在跑 `npm run build:cuda` 出来的包，拿到 CUDA 机器上会因缺 DLL 起不来。
要在 app 里用 CUDA，必须先给 stage 脚本补上 DLL 拷贝 + Tauri resources 配置。

纯验证 exe 则零改动：解压后把模型拷过去，直接
`llama-funasr-sensevoice.exe -m sensevoice-small-q8.gguf --vad fsmn-vad.gguf -a x.wav --backend cuda`。

### macOS 移植清单（M5 调研结论）

**ASR 引擎有 macOS 版，但只有 Apple Silicon**：`funasr-llamacpp-macos-arm64.tar.gz`（7 MB）。
**没有 Intel Mac（x86_64）版本** —— 上游只发布了 linux-x64 / linux-arm64 / macos-arm64 / windows-x64。

所以**不是"只替换模型、打包即可"**。按工作量排序：

| # | 改动 | 说明 |
|---|---|---|
| 1 | **系统声音采集要重写** | 现在靠 WASAPI loopback（cpal 里「输出设备 + `build_input_stream`」）。macOS 上 cpal **没有** loopback，必须改用虚拟声卡（BlackHole / Loopback）当普通输入设备，或走 ScreenCaptureKit。**这是 M5 的主要工作量** |
| 2 | `config.rs` 里 `.exe` 硬编码 | `root.join("llama-funasr-sensevoice.exe")` → 要按平台拼后缀（macOS 无后缀） |
| 3 | 麦克风权限 | macOS 必须在 Info.plist 声明 `NSMicrophoneUsageDescription`，否则一录音直接崩；经 `bundle.macOS` 配置 |
| 4 | `tauri.conf.json` | `targets: ["nsis"]` → macOS 用 `["app", "dmg"]`；`icon.icns` 已有 |
| 5 | 签名 / 公证 | 分发给他人需 Apple Developer 账号做 codesign + notarize，否则 Gatekeeper 拦截 |
| 6 | 打包资源 | `externalBin` 要放 macos-arm64 的二进制（stage 脚本的 `hostTriple()` 已能自动识别 triple 与后缀，无需改） |

已经天然跨平台、**不用改**的：
- `asr.rs` 的 `hide_console_window()` 已有 `#[cfg(not(target_os = "windows"))]` 空实现
- `main.rs` 的 `windows_subsystem` 是 `cfg_attr` 条件编译
- `symphonia` / `hound` / `rusqlite(bundled)` / `cpal` 本身都是跨平台的

**验证手段**：Windows 上 `cargo check --target aarch64-apple-darwin` 只能走到 `cc-rs` 就断
（缺 macOS 的 C 工具链，`rusqlite/bundled` 要编 SQLite amalgamation）——
属于**环境限制，不是代码问题**。真正的编译与运行必须在 macOS 上做。

---

## 2026-10-14 追加：会议纪要提示词可自定义

设置页「大模型服务」里新增一个**默认折叠**的块，展开可以看和改生成纪要用的提示词。

### 设计决策

| 决策 | 理由 |
|---|---|
| **默认值就是内置提示词** | 用户展开就能看到全文照着改，而不是面对一个空框猜格式 |
| **正文由程序追加在提示词后，不要占位符** | 少一套占位符语法要教、要校验；用户写"要求"即可 |
| **清空 = 退回内置默认** | `effective_prompt()` 兜底，避免把空提示词发给模型让它自由发挥 |
| **只作用于最终成文（single-pass / reduce）** | `map_prompt` 是 map-reduce 的内部压缩环节。若把用户的成文要求也塞进去，会要求模型对**每个片段**都产出一份带三个二级标题的文档 —— 既浪费 token，又让要点被格式污染。用户要的是"纪要长什么样"，不是"每段怎么压缩" |
| 后端加 `summary_prompt_default` 命令 | 「恢复默认」按钮需要拿到内置文本，前端不该再抄一份 |

### 改动点

`summary.rs`（`DEFAULT_SUMMARY_PROMPT` + `effective_prompt()` + 两个 builder 收 `instruction`）、
`config.rs`（`summary_prompt` 字段 + `default_summary_prompt()`）、
`lib.rs`（命令 + 注册）、`types.ts` / `api.ts` / `SettingsView.tsx`。

### 验收

- `cargo test --lib`：**96 passed / 0 failed**（92 → 96，新增 summary 3 + config 1）
- 编译告警：0；`npx tsc --noEmit`：无错
- 新增测试：空白提示词回退默认、自定义提示词原样使用、最终提示词=用户提示词+正文、
  自定义提示词能过 JSON 往返（config 侧）、老配置缺字段时补上内置默认

---

## 2026-10-15：CUDA 变体打包修好 + 仓库清理

### CUDA DLL 缺口（修复上面那条「已知缺口」）

**问题**：CUDA 包除 exe 外还带 `cublas64_13.dll` / `cublasLt64_13.dll`，必须和 exe 同目录，
否则目标机上启动即失败。旧 `stage-asr.mjs` 只拷 exe，产出的包必挂。

**修法**（两处）：

| 改动 | 位置 | 作用 |
|---|---|---|
| 按变体拷 DLL | `scripts/stage-asr.mjs` | cuda 变体把 `$ROBIN_SRC/runtime/funasr/` 下所有 `cublas*.dll` 与 `NVIDIA-CUDA-LICENSE.txt` 拷到 `src-tauri/resources/cuda/`；一个 DLL 都没找到就报错退出（许可缺失只警告）。切 cpu/vulkan 时清掉该目录 |
| 落到 exe 同目录 | `src-tauri/tauri.cuda.conf.json` | `bundle.resources` 把 `resources/cuda/*` 映射到资源根目录；Windows 上资源根目录 = exe 所在目录 |

**两个关键确认**：

- **映射只能放在 cuda 变体配置里，不能放基座**：Tauri 对「匹配不到任何文件的 glob」是**硬报错**
  （`GlobPathNotFound`），放基座会让 cpu/vulkan 构建直接失败。
- **`--config` 是 RFC 7396 递归合并**（tauri-cli `helpers/config.rs` 里 `json_patch::merge`），
  所以 cuda 配置只加 `bundle.resources` 一个键，**不会覆盖**基座的 `externalBin` / 模型映射。
  这也是 `.vulkan.conf.json` 只写 productName/identifier 却能出完整包的原因。

**用前缀匹配而不是写死文件名**：CUDA 版本一升，DLL 版本号就变（`cublas64_12.dll`…），`/^cublas.*\.dll$/i` 更稳。

**验证**（先用假源目录跑 staging，再下了真 CUDA 包跑完整构建）：

- 假 `$ROBIN_SRC` 里放 `-cuda.exe` + 两个假 DLL + 模型 → `node scripts/stage-asr.mjs cuda` 后
  `binaries/` 出 exe、`resources/cuda/` 出两个 DLL、`resources/models/` 出模型；`readme.txt` 之类非 DLL 不被误拷。
- 假源里去掉 DLL → 脚本报错退出（exit 1），不产出缺 DLL 的包。
- 先 stage cuda 再 stage cpu → `resources/cuda/` 被清空，不会把 CUDA 的 DLL 混进 CPU 包。
- **真包**：下载 `funasr-llamacpp-windows-x64-cuda.zip`（sha256 校验一致）→ 解压出的 `llama-funasr-sensevoice.exe`
  改名 `llama-funasr-sensevoice-cuda.exe`（避免和 CPU 版同名）+ 两个 DLL + 许可放进 `$ROBIN_SRC/runtime/funasr/`
  → `npm run build:cuda` 产出 `知更鸟 (CUDA)_0.1.0_x64-setup.exe`（约 615 MiB）。
  `target/release/` 里 `cublas64_13.dll` / `cublasLt64_13.dll` / `NVIDIA-CUDA-LICENSE.txt` 确实和 `robin.exe` 同一层。
- exe 确认是 CUDA 构建：导入 `cublas64_13.dll`、25 处 `ggml_cuda` 引用；`--backend cpu` 端到端跑通。
- ⚠️ **CUDA 推理未在真机验证**：`--backend cuda` 报 `no GPU backend is available`。
  这台开发机只有 Intel 核显（Vulkan 只枚举出 `Intel(R) Graphics`，也没有 `nvidia-smi`），没有 N 卡。
  本文件后面「⚠️ CUDA 在 GTX 1060 上的实测」那组数据来自**另一台装有 GTX 1060 的机器**，
  结论（架构不匹配：构建只含 `sm_86`，1060 是 `sm_61`）见那一节。

### 仓库清理

- 删 `public/tauri.svg`（Tauri 模板自带、全仓库无引用）。
- 删 `testdata/`（sample.wav / sample.srt，被 .gitignore 忽略且无任何引用）。
- `session.rs`：去掉 `#![allow(dead_code)]`，删掉从未被生产代码读取的 `transcript` / `summary` / `metadata`
  三个字段（清单/转写/纪要的文件名归 `history.rs` 的常量管，这里是重复的）。
- `mix.rs`：删 `Resampler::new`（全仓库无人调用；生产走 `with_step`，测试走 `with_lengths`）。
- `recorder.rs` + `types.ts`：删 `RecorderState::Stopping` 变体（从未被构造，前端也没处理 `"stopping"`）。

### 验收

- `cargo test --lib`：**96 passed / 0 failed**（与清理前一致）
- 编译告警：0；`npx tsc --noEmit`：无错


## 2026-10-15（续）：通用版安装包（CPU + Vulkan 自动选路）

### 为什么要做

需求是「一个包适配所有人」：有 GPU 用 GPU、没有就看核显、再没有用 CPU，全自动。拆开是三个包：
**通用版（CPU + Vulkan）**、CPU 版（已有）、CUDA 版（已有）。Vulkan 跨厂商（Intel / AMD / NVIDIA
都有驱动），所以通用版一个包能覆盖绝大多数机器；CUDA 版留给 N 卡用户榨性能。

### 设计要点

- **命名约定**：主引擎在所有变体里都叫 `llama-funasr-sensevoice.exe`。这样 `config.asr_executable`
  的默认值、`load()` 的路径自愈、设置页「引擎文件缺失」警告**都不用改**。附加引擎叫
  `llama-funasr-sensevoice-<slug>.exe`；通用版 = 主引擎（CPU）+ `llama-funasr-sensevoice-vulkan.exe`。
- **候选顺序**（`asr.rs::engine_candidates`，纯函数、`exists` 闭包注入所以能单测）：
  `-vulkan.exe` → `-cuda.exe` → 主引擎（依次试 `--backend vulkan` / `cuda` / `cpu`）。
  命中的 `(Backend, PathBuf)` 缓存进进程内的 `AUTO_BACKEND`，只探测一次。
  主引擎那条之所以要试三个参数：单变体包的主引擎是哪个后端取决于装的是哪个包，文件名里看不出来。
- **设置页「本包内置」**：这需要知道主引擎是哪个构建，而文件名里没有 —— 所以让 staging 写出
  `resources/meta/asr-engines.json`（`{"engines":["cpu","vulkan"]}`），`asr_info` 读它。
  读不到就不显示这一行（宁可不说，也不要说错）。这是本次唯一新增的随包文件。
- **`externalBin` 必须整体列全**：`--config` 是 RFC 7396 合并，**数组是替换而不是追加**，
  所以 `tauri.universal.conf.json` 里要把主引擎与 `-vulkan` 两个都写上。
- **staging 泛化**：`VARIANTS[key].candidates` → `engines: [{ slug, target, candidates }]`，
  逐项拷成 `binaries/<target>-<triple>.exe`。缺任一引擎就整体报错退出，不产出名不副实的包。

### 实测：各构建支持哪些后端（本机 Intel 核显）

| 构建 | `--backend cpu` | `--backend vulkan` | `--backend cuda` |
|---|---|---|---|
| CPU 版 | ✅ | ❌ | ❌ |
| Vulkan 版 | ✅ | ✅（Intel(R) Graphics） | ❌ |
| CUDA 版 | ✅ | ❌ | ✅（需 N 卡） |

**结论**：CPU 后端是 ggml 自带的，**每个构建都有** —— 所以 cuda 版在没有 N 卡的机器上会退回 CPU
而不是直接失败（之前 README 里「CUDA 版没有 CPU 兜底」的说法是错的，已改）。Vulkan / CUDA 是可选后端，
只有对应构建里才编进去。后端不匹配时运行时在**加载模型之前**就报错退出，所以 `auto` 挨个试的代价很小。

**顺带纠正一个旧判断**：这台机器的 Intel 核显**有可用的 Vulkan 驱动**
（`ggml_vulkan: 0 = Intel(R) Graphics | uma: 1`），通用版的 Vulkan 这条路能在本机端到端验证 ——
之前「本机没有 Vulkan 驱动」的说法是错的。

### 顺带：ASR 大文件搬进项目内的 `vendor/`

原来 staging 的默认源目录在**仓库外**（另一个旧项目的目录），等于「**换机器或删掉那个目录就打不了包**」。
现在把 staging 需要的东西搬进 `Robin/vendor/`（`.gitignore` 忽略，约 800 MB）：

```
vendor/runtime/funasr/   # CPU / Vulkan / CUDA 三个引擎 exe + cuBLAS DLL + NVIDIA 许可
vendor/models/funasr/    # sensevoice-small-q8.gguf + fsmn-vad.gguf
```

`stage-asr.mjs` 的默认 `sourceRoot` 改成 `<projectRoot>/vendor`，`ROBIN_SRC` 覆盖能力保留。
用 `mv` 而不是 `cp`（同一分区，瞬时完成，不占双份磁盘）。

至此**项目不再引用任何仓库外的目录**（运行时依赖只有 Windows 自带的 WebView2）。

### 验收

- staging：cpu / vulkan / cuda / universal 四个变体都跑通；`asr-engines.json` 内容与变体一致；
  用假 `$ROBIN_SRC`（只放 CPU exe）跑 universal → 报错退出（exit 1），不产出缺 Vulkan 的包。
- `npm run build:universal` → `知更鸟 (通用版)_0.1.0_x64-setup.exe`（244.02 MiB）。
  `target/release/` 里 `llama-funasr-sensevoice.exe`（CPU）与 `llama-funasr-sensevoice-vulkan.exe`
  **都在** `robin.exe` 同一层，`meta/asr-engines.json` 也到位（证明 `resources/meta/*` 的映射生效）。
- **端到端**（新增 `examples/asr_probe.rs`，打印实际选中的后端）：
  - 通用版布局（`target/release`，CPU + Vulkan）跑 `auto` → **实际使用：Vulkan**（走 `-vulkan` 兄弟文件）
  - CUDA 布局（只有 cuda exe，无 N 卡）跑 `auto` → **实际使用：CPU**
    （Vulkan / CUDA 两次失败被跳过，落到 CPU 兜底）
  - CPU 布局（只有 CPU exe）跑 `auto` → **实际使用：CPU**
- 回归：`tauri build --no-bundle`（cpu 变体）正常，`target/release/meta/asr-engines.json` 内容为 `["cpu"]`
  —— 基座配置新加的 `resources/meta/*` 映射对单变体包同样成立。
  （cpu / cuda 的**安装包**本次没有重打，只验证了 staging 与资源落地。）
- `cargo test --lib`：**101 passed / 0 failed**（96 → 101：新增 4 条候选顺序 + 1 条 slug 往返）
- 编译告警：0（`cargo check --all-targets`）；`npx tsc --noEmit`：无错


## 2026-10-15（续 2）：ASCII 路径 + 耗时记录 + 生成中样式 + CUDA 实测

用户提了 6 条，逐条处理。

### 1. 安装目录 / 会议目录改 ASCII

**问题**：安装包默认装到 `%LOCALAPPDATA%\知更鸟\`。模型路径（`resource_dir/models/*.gguf`）
要作为命令行参数传给 FunASR 子进程，中文路径在子进程里被按 ANSI 解码成乱码，模型加载不上。

**先确认 Tauri 能不能只改目录、不改显示名**：读 `@tauri-apps/cli` 里内嵌的 NSIS 模板，
`nsis` 配置可选项只有 `template` / `installerHooks` / `installMode` / `languages` / `startMenuFolder` …
**没有 `installDir`**。默认目录来自模板里的：

```
!define PLACEHOLDER_INSTALL_DIR "placeholder\${PRODUCTNAME}"
InstallDir "${PLACEHOLDER_INSTALL_DIR}"
...
${If} $INSTDIR == "${PLACEHOLDER_INSTALL_DIR}"
  !else if "${INSTALLMODE}" == "currentUser"
    StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"
```

`installerHooks` 只在 `Section Install` 里、`SetOutPath $INSTDIR` **之后**插入，
改不了目录选择页的默认值。所以要么自带一份 1000 行的 `installer.nsi`，要么让 `productName` 变 ASCII。

**决定：`productName` 用英文名**（`Robin` / `Robin (Vulkan)` / `Robin (CUDA)` / `Robin (Universal)`）。
理由：项目自己的定位就是「知更鸟 / Robin」双名；维护一份自定义 NSIS 模板的成本远大于收益，
而且模板一旦跟 Tauri 版本漂移就是构建直接失败。**窗口标题仍是「知更鸟」**
（`app.windows[].title`，与 `productName` 无关），配置目录也仍由 `identifier` 决定，不受影响。

### 2. 默认会议目录 = 安装目录下的 `Meetings`

`config.rs` 的 `exe_root()` 改名为公开的 `exe_dir()`（语义更准：它就是安装目录）；
`lib.rs::setup()` 里不再注入 `app_data_dir()/Meetings`，改成一个 `default_storage_dir()`：

- 首选 `<安装目录>/Meetings`（`create_dir_all` 成功就用它）
- 失败（装到只读位置）退回 `app_data_dir()/Meetings` 并 `eprintln!` 说明

> 老配置里已经写死了旧的 `storage_dir`，升级后不会自动搬 —— 这是有意的：
> 用户可能已经把录音放进去了，程序不该擅自改路径。要搬在设置页改一下即可。

### 3. 记录耗时与实际后端

**新增清单字段**（`metadata.json`，都可选，老文件读出来是 `null`）：

| 字段 | 含义 |
|---|---|
| `transcribe_secs` | 转写耗时（秒） |
| `summary_secs` | 生成纪要耗时（秒） |
| `asr_backend` | **实际**用的后端（`CPU` / `Vulkan` / `CUDA`），不是设置里的 `auto` |
| `asr_device` | 实际跑推理的显卡名，如 `NVIDIA GeForce GTX 1060` |

- 计时点：`AsrRunner::transcribe` 里 `Instant::now()` 包住整个候选尝试过程（含 `auto` 挨个试的
  那点开销，那本来就是用户等的时间）；`generate_summary` 只计大模型那一步，读库/读配置是毫秒级。
- **总耗时 = 转写 + 纪要**：两者是先后跑的（`session.tsx` 里就是 `await` 完转写再 await 纪要），
  所以直接相加。界面上只有两项都存在时才显示「合计」，只有一项时它就是那一项、写出来是噪音。
- `asr_device` 的来源：**解析引擎 stderr**。Vulkan 构建会打印
  `initializing vulkan backend on Vulkan0 (NVIDIA GeForce GTX 1060)`，CUDA 构建打印
  `Device 0: NVIDIA GeForce RTX 3080, compute capability 8.6, VMM: yes`。CPU 构建什么都不打印。
  认不出来就返回 `None`（宁可只说后端，也不要说错设备）。
- **索引表结构没动**（耗时只在详情页显示，列表不需要），所以 `SCHEMA_VERSION` 保持 3，
  不触发重建 —— 少一次"删表重建"的风险。
- 导出 Markdown 也带上「转写引擎 / 转写耗时 / 纪要耗时」，排查"这场怎么这么慢"时最有用。

### 4. 生成中的明显样式

原来只在 tab 后面挂一行 `正在重新转写…` 的小字。改成：

- 内容区外面套一层 `relative`，转写 / 生成纪要时用 `absolute inset-0` 的遮罩盖住
  （`bg-white/70 backdrop-blur-[2px]`），中间一张卡片：大号 spinner + 标题 + 说明 + 进度条。
- 转写拿不到百分比 → 进度条用 `animate-pulse` 的一段表示「还在动」；
  生成纪要有 `summary-progress` 的 `current/total` → 走真实百分比。
- 按钮同步变 `转写中…` / `生成中…` 并带小 spinner。
- 删除 / 改名 / 导出是秒级操作，仍用原来那行小字，不为它们盖遮罩。

### 5. 后端文案消歧

原来的下拉框是 `自动（优先 GPU）` + `CPU / Vulkan / CUDA` —— **选项里根本没有叫 GPU 的那一项**，
用户自然会以为 CUDA 是唯一的 GPU 选项。改成（集中在 `src/lib/asr.ts`）：

| 值 | 新文案 |
|---|---|
| `auto` | 自动（优先独显，其次核显，最后 CPU） |
| `cpu` | CPU（纯软件，兼容性最好，速度最慢） |
| `vulkan` | Vulkan（核显 / 非 NVIDIA 显卡；N 卡也能用） |
| `cuda` | CUDA（仅 NVIDIA 独显，且需较新架构） |

另外：设置页「本包内置」改成 `CPU / Vulkan（核显 / 通用 GPU）/ CUDA（NVIDIA 独显）`，
并加一句「各版本用的是同一个模型，差别只在推理引擎」—— 顺手纠正一个常见误解。
录音页加了一行「上次实际使用」，详情页 meta 行显示「引擎 Vulkan · NVIDIA GeForce GTX 1060」。

### 6. ⚠️ CUDA 在 GTX 1060 上的实测：不可用

下面这组数据测自一台**装有 GTX 1060 的机器**（不是当前这台 —— 当前这台只有 Intel 核显）。实测：

```
$ vendor/runtime/funasr/llama-funasr-sensevoice-cuda.exe ... --backend cuda
ggml_cuda_init: failed to initialize CUDA: (null)
CUDA backend requested, but no GPU backend is available; build with -DGGML_CUDA=ON
```

**根因**：官方 CUDA 构建只含一种架构的机器码。

```bash
grep -a -o "sm_[0-9]\{2,3\}" llama-funasr-sensevoice-cuda.exe | sort -u
# → sm_86（18 处，且 grep compute_ 无结果 → 没有 PTX，不存在 JIT 兜底）
```

GTX 1060 = Pascal = **计算能力 6.1**。CUDA 的 cubin 只在**同一主版本内向前兼容**
（`sm_86` 能跑 8.6/8.7/8.9），跨主版本不行。所以旧文档里
「CUDA arch 86 —— GTX 10 系 ~ RTX 40 系等绝大多数 N 卡」这句是**错的**，已改正：

| 显卡 | 计算能力 | CUDA 版 |
|---|---|---|
| RTX 30 系 / 40 系 | 8.6 / 8.9 | ✅ |
| GTX 10 系（含 1060） | 6.1 | ❌ 退回 CPU |
| GTX 16 系 / RTX 20 系 | 7.5 | ❌ 退回 CPU |
| RTX 50 系 | 12.0 | ❌ 需 blackwell 构建 |

**Vulkan 才是这块卡的答案**。同一段音频（`testdata/27695973327-1-30216.mp3` 前 3 分钟 → 16k 单声道 wav）：

| 后端 | 耗时 | 实时倍率 |
|---|---|---|
| CPU | **106.1 秒** | 1.7× |
| Vulkan（GTX 1060） | **21.1 秒** | 8.5× |

**快 5 倍**。Vulkan 的 stderr 明确认出了独显：

```
ggml_vulkan: 0 = NVIDIA GeForce GTX 1060 (NVIDIA) | uma: 0 | ...
ggml_vulkan: 1 = Intel(R) UHD Graphics 630 (Intel Corporation) | uma: 1 | ...
initializing vulkan backend on Vulkan0 (NVIDIA GeForce GTX 1060)
```

> 想给 GTX 10/16 系、RTX 20 系做 CUDA 包，得 `cmake -DGGML_CUDA=ON -DCMAKE_CUDA_ARCHITECTURES=61` 重建。
> 本机装了 CUDA Toolkit 12.4（有 `nvcc`）但**没有 MSVC（`cl.exe`）**，nvcc 在 Windows 上要它做宿主编译器，
> 所以这条路暂时走不通。

**打包策略**：对外只发**两个包** —— 通用版（CPU + Vulkan，默认推荐）与 CUDA 版（RTX 30/40 系）。
`stage-asr.mjs` 里给 cuda 变体加了 `notice`，跑 `npm run stage:cuda` 时会把这段架构限制打出来，
免得以后又有人以为"装了 CUDA 包就能用 N 卡"。

### 改动清单

**后端**

- `config.rs`：`exe_root()` → 公开的 `exe_dir()`；默认 `storage_dir` = `exe_dir()/Meetings`
- `lib.rs`：新增 `default_storage_dir()`（含只读回退）；`run_asr` 返回 `(Transcript, RunInfo)`；
  `asr-finished` 事件带上 `backend` / `device` / `secs`；新增 `summary-finished` 事件；
  `generate_summary` 计时并写进清单
- `asr.rs`：新增 `RunInfo { backend, device, secs }`；`transcribe` 返回 `(Transcript, RunInfo)`；
  新增 `parse_device()`（从 stderr 认显卡）
- `history.rs`：清单新增 4 个字段并透出到 `MeetingDetail`；`persist_transcript` 收 `&RunInfo`；
  `write_summary` 收 `summary_secs`；导出 Markdown 带引擎与耗时；新增 `format_secs()`
- `examples/asr_probe.rs`：打印设备名与耗时

**前端**

- 新增 `src/lib/asr.ts`：后端文案、`describeBackend()`、`totalSecs()`、CUDA 提示语
- `types.ts`：`MeetingDetail` 补 4 个字段；新增 `AsrFinished` / `SummaryFinished`
- `session.tsx`：监听两个事件，暴露 `lastRun` / `summarySecs` / `totalSecs`
- `format.ts`：新增 `formatSeconds()`（与后端 `format_secs` 对齐）
- `MeetingDetailView.tsx`：生成中遮罩 + 引擎/耗时展示
- `RecordView.tsx`：完成卡片显示引擎与耗时；信息栏加「上次实际使用」
- `SettingsView.tsx`：下拉框文案、本包内置、CUDA 架构提示
- `Sidebar.tsx`：完成后显示总耗时

**打包**

- 四个 `tauri*.conf.json`：`productName` 改 ASCII
- `scripts/stage-asr.mjs`：变体 label 更新；cuda 变体加架构 `notice`

### 验收

- `npx tsc --noEmit`：无错
- `npm run build`：通过（JS 282.42 KB / CSS 25.2 KB）
- `cargo test --lib`：**110 passed / 0 failed**（2026-10-16 在装有 Rust 1.99 + MSVC 的机器上补跑，0.45s）
- `cargo check --all-targets`：0 warning / 0 error
- 真机实测：CUDA 在 GTX 1060 上失败、Vulkan 快 5 倍（数据见上）
- 安装包：`Robin (Universal)` 244 MiB / `Robin (CUDA)` 615 MiB 已重打（含新图标与 `installerIcon`）

> ⚠️ 本轮改完时 `cargo test --lib` 一直是「未跑」—— 当时那台机器没有 Rust / MSVC。
> 换到有工具链的机器后**一次通过，代码无需改动**。

## 2026-10-16：要不要改用 Python 后端？—— 决策：不换

### 问题

官方 CUDA 构建只含 `sm_86`，GTX 10/16 系、RTX 20 系装上去会退回 CPU（见上面「CUDA 在 GTX 1060 上的实测」）。
于是有个很自然的想法：**FunASR 本来就有 Python 版，改用 Python 后端是不是就绕开这个架构问题了？**

### 结论

**技术上确实能绕开，但不换。** 理由不是「Python 慢」，而是**这是笔亏本买卖** ——
同样的效果，Vulkan 用 15 MB 就拿到了。

### 为什么 Python「看起来能行」

不是 Python 的功劳，是 **PyTorch 官方 wheel 一次性预编译了包含 6.1 在内的多架构内核（cubin + PTX）**。

CUDA「机器码绑架构」是 CUDA 本身的性质，跟上层用什么语言无关。FunASR 的 llama.cpp 构建只编了
`sm_86` 一种，而 PyTorch 的发行包编了一大批 —— **差别在发行策略，不在语言能力**。

### 为什么不换

| 代价 | 说明 |
|---|---|
| 体积 | PyTorch CUDA wheel 约 **2–3 GB**（还要带 Python 运行时）。现在整套安装包 **244 MB**、模型全在里面，「随包自带、不做首次下载」这条约束基本守不住 |
| **架构支持同样在过期** | 见下一节。换 Python 只是把问题**推迟**，不是解决 |
| 依赖地狱 | FunASR(Python) + torch + torchaudio + modelscope + numpy/librosa… 版本矩阵是出名的难搞；现在这条路是**一个自包含 exe**，零依赖 |
| 分发 | 桌面应用里塞 Python 只能 PyInstaller / 嵌入式解释器（脆弱、更慢更大），或要求用户自己装 Python + torch |
| 启动 / 内存 | `import torch` + 加载模型是秒级、常驻内存高；现在那个 exe 是毫秒级 |

### 关键证据：PyTorch 也在淘汰 Pascal

这不是「Python 能永久解决」，而是**同一个时钟在走**：

- **NVIDIA**：*"Architecture support for Maxwell, Pascal, and Volta is considered feature-complete.
  Offline compilation and library support for these architectures have been removed in CUDA Toolkit 13.0."*
  —— <https://docs.nvidia.com/cuda/archive/13.0.0/cuda-toolkit-release-notes/index.html>
- **PyTorch**：*"CUDA 12.6 wheels will no longer be published from PyTorch 2.15
  (drops Maxwell / Pascal / Volta)"*
  —— <https://dev-discuss.pytorch.org/c/release-packaging/25>

要留在 1060 上，就只能**钉死老版本 PyTorch + 老 CUDA wheel**，然后跟着它一起腐烂。

### 真正解决问题的是 Vulkan

**Vulkan 是驱动层的 API，没有「按架构预编译」这一步** —— 编出来的是 SPIR-V 中间码，
由各家显卡驱动在运行时翻成自己架构的机器码。所以**一个构建能同时覆盖核显、A 卡、N 卡、老卡、新卡**。

实测：同一段 3 分钟音频，Vulkan **21.1 秒** vs CPU **106.1 秒**（快 5 倍），而 Vulkan 构建只有 **14.8 MB**。

### 如果就是要给老卡 CUDA（可选项，暂不做）

正确做法是**自己编一个多架构的 llama.cpp 构建**，而不是换 Python：

```bash
cmake -DGGML_CUDA=ON -DCMAKE_CUDA_ARCHITECTURES="61;75;86;89"
```

- ⚠️ **要用 CUDA Toolkit 12.x，不能用 13.x** —— 13.0 起已移除 Maxwell/Pascal/Volta 的离线编译与库支持（见上）。
- 本机工具链现状：**MSVC 已就位**（VS2022 Community，`cl.exe` 在），**只缺 CUDA Toolkit**。

### 本轮（2026-10-16）其他改动

- `cargo test --lib` → **110 passed / 0 failed**、`cargo check --all-targets` → 0 warning
  （详见上一节「验收」）
- 安装包重打为 `Robin (Universal)` 244 MiB / `Robin (CUDA)` 615 MiB
  （含新图标、`installerIcon`，以及下面这些界面改动）
- `scripts/stage-asr.mjs` 新增清理：`target/{release,debug}/` 里**不属于当前变体**的引擎 / cuBLAS 运行时，
  以及**同名但内容过期**的主引擎 —— 主引擎各变体同名，光看文件名认不出里面是哪个后端，
  会让「按目录找引擎」的 `asr_probe` 报告错的后端。文件被占用时只警告、不拦构建。
- 📌 **纠正一处机器混淆**：文档里「本机现在有 GTX 1060」指的是**另一台机器**。
  当前这台开发机只有 Intel 核显（Vulkan 只枚举出 `Intel(R) Graphics`，没有 `nvidia-smi`）。
- **CUDA 架构限制在客户端里说清楚**（原来是「装了 CUDA 包却静默退回 CPU，用户只看到变慢」）：
  - `CUDA_CAVEAT` 补全：RTX 30 / 40 可用，GTX 10/16 与 RTX 20 不兼容，RTX 50 要 blackwell 构建
  - 新增 `cudaFallbackHint()`：本包含 CUDA 却实际跑了 CPU、且后端设置是自动 / CUDA 时，
    **录音完成卡片**直接点名解释（用户自己选 CPU 时不打扰）
- **README 新增「Vulkan 适用性」**：Vulkan 不分核显 / 独显（驱动层 API，编出的是 SPIR-V 中间码），
  哪些世代起支持、以及 Pascal 不在 NVIDIA 最新「Vulkan 1.4 完整支持」档、580 分支是最后的 Pascal 驱动分支。

## 2026-10-16（续）：用户实测报回的三个 bug

用户装上新包后反馈「引擎还是被截断」「生成纪要没生效」。查下来是**三个独立的 bug**，
其中两个跟界面无关 —— 一开始我把「截断」归因于前端 `truncate`，**判断错了**。

### 1. 显卡名被括号截断（后端解析 bug，不是界面问题）

`asr.rs::parse_device` 原来是 `split_once('(')` 再 `split_once(')')`：

```
... initializing vulkan backend on Vulkan0 (Intel(R) Graphics)
                                                ↑ 第一个 '('    ↑ 第一个 ')'（在名字中间）
→ "Intel(R)"
```

显卡名 **`Intel(R) Graphics` 自带括号**，所以被切断成 `Intel(R`。
之前一直没暴露，是因为 GTX 1060 那台设备名是 `NVIDIA GeForce GTX 1060`，**不含括号**。

**修法**：取「**第一个 `(` 到最后一个 `)`**」。

⚠️ 中间翻过一次车：我先写成 `rfind('(') .. rfind(')')`，结果名字里的 `(` 被当成起点，
切出 `R) Graphics` —— 是当场加的回归测试 `keeps_parentheses_inside_the_vulkan_device_name`
抓出来的。**前端 `truncate` 也是真问题，但它只是次要的一层**（上一轮已改）。

### 2. 「生成纪要」阶段不显示（新阶段漏接线）

上一轮给 `JobPhase` 加了 `"summarizing"`，但 `RecordView` 里
`isProcessing` 仍只判 `saving || transcribing` —— 进入生成纪要时
`isLive` 和 `isProcessing` 同时为 false，卡片掉回「开始记录会议」的开始页，
看起来就像流程直接结束了（底下那个小流程条根本注意不到）。

**修法**：`isProcessing` 补上 `summarizing`。

### 3. 纪要生成必然失败：接口地址被拼了两次

`summary.rs` 原来写死 `format!("{}/chat/completions", base)`。
用户把设置里的「接口地址」填成了**完整端点**（`…/v1/chat/completions`），于是：

```
…/v1/chat/completions/chat/completions   → 404
```

而报错只显示「纪要生成失败」，完全看不出是地址重复 ——
这次是靠手工读 `config.json` 才定位的。**这正是 `docs/TODO.md` 第 1 条（运行日志落盘）的动机。**

**修法**：新增 `endpoint_url()`，base 已经以该路径结尾就不再拼一次（OpenAI 与 Anthropic 两条路径都走它）；
设置页那一栏改名 **「接口地址（Base URL）」** 并加提示「末尾的 `/chat/completions` 可带可不带」。

### 验收

- `cargo test --lib` → **112 passed / 0 failed**（新增 3 条：括号设备名、CUDA 设备名、地址不重复）
- `npx tsc --noEmit` / `npm run build`：通过
- **端到端**：`asr_probe` 输出由 `实际使用：Vulkan · Intel(R` 变为
  **`实际使用：Vulkan · Intel(R) Graphics`** —— 证明后端解析修好了
- 安装包重打：`Robin (CUDA)` 615 MiB / `Robin (Universal)` 244 MiB

---

## 2026-10-17：导入模式自动纪要失效 + 运行日志落盘 + 纪要失败可见

用户实测报回两条，加上 `docs/TODO.md` 第 1 条，一起做掉了。

### 1. 导入模式下「自动生成纪要」静默失效

**现象**：开着自动纪要，**录音**模式一切正常（阶段条走到「生成纪要」、历史里亮出「纪要」标签），
**导入**模式却什么都不发生 —— 不生成纪要、历史里没标签、阶段条还是原来四格。

**根因**：`src/lib/session.tsx` 里录音和导入是**两条独立流程**。
`runTranscription` 里写了「转写完 → 看配置 → 生成纪要」，
而 `importAudio` 压根没调 `generateSummary`，还硬编码了：

```ts
setSummaryPlanned(false); // 导入不走自动纪要，流程条别多一格
```

注释写得理直气壮，但它和设置页那个开关是矛盾的。**同一件事有两份实现，就一定会有一份落后。**

**修法**：抽出 `runSummaryStep(directory, config)` 与 `summaryIsPlanned(config)`，
两条路径都调它。流程条的「生成纪要」格子改由 `summaryIsPlanned()` 统一决定
（开关开着但没填 API Key 不算 —— 那一步永远走不到）。

### 2. 纪要「有时成功、有时失败但没有任何提示」

用户原话：*「似乎是有时成功有时应该是失败的，但没有任何提示，只是没有生成内容，但理论应该有的」*。
顺着这句话查，一共挖出 **4 个各自独立的静默失败点**：

| # | 问题 | 后果 |
|---|---|---|
| 1 | `content` 是空字符串时 `.as_str()` 返回 `Some("")`，被当成生成成功 | 写下一个空的 `summary.md`，界面「跑完了但什么都没生成」 |
| 2 | OpenAI 兼容分支**没传 `max_tokens`**（Anthropic 分支传了） | 服务端可能套用很小的默认值 → 纪要悄悄截断甚至空正文，而响应仍是 200 |
| 3 | `reqwest::Client::new()` **没有任何超时** | 服务端挂住时界面永远转圈，既等不到结果也看不到错误 |
| 4 | `content` 只认字符串 | Anthropic（一直是 `[{type,text}]`）与部分兼容实现永远拿不到内容 |

**修法**：

- 空正文**直接报错、且不落盘**（`lib.rs::generate_summary` 也加了一道兜底）。
- 两个分支都显式传 `max_tokens`。
- 客户端设建连 20s / 总 300s 超时。
- 新增 `extract_text()`，字符串与数组形态都支持。
- 错误信息带上**最终 URL、HTTP 状态码、响应体前 1500 字符**；
  先取 `response.text()` 再自己解析 JSON —— 失败响应常常不是 JSON（网关返回 HTML 错误页），
  直接 `response.json()` 会把「服务端到底说了什么」丢掉。
- 「200 但没正文」时按 `finish_reason` / `reasoning_content` 给出**对症**的解释，
  而不是一句「没有找到文本内容」。

顺带修掉一处**口径不一致**：列表页 `has_summary` 看「`summary.md` 在不在」，
详情页看「内容空不空」。一个空文件会让列表亮出「纪要」标签、点进去什么都没有。
现在统一走 `history::has_summary()`（存在**且非空**）。

### 3. 运行日志落盘（TODO 第 1 条）

新增 `src-tauri/src/logging.rs`：写到 **`<安装目录>\logs\robin-YYYY-MM-DD.log`**
（和 `Meetings/` 并列，用户一眼能找到），按天轮转、保留天数进 config
（`log_retention_days`，默认 7）。安装目录不可写时退回应用数据目录。

记什么：ASR 子进程的**完整命令行**与 **stderr**、音频预处理（MP4/M4A → WAV）、
纪要请求的**最终 URL / 模型 / HTTP 状态码 / 响应体前 1500 字符**、各处耗时、启动信息。

> ⚠️ **API Key 一律过 `logging::redact()`**（头尾各留 3 位 + 总长度），
> 长度信息保留是有用的：能帮用户确认「是不是少粘了一段」。

设置页新增「**数据与日志**」区块：安装目录 / 配置目录 / 日志目录 + 「打开日志文件夹」按钮，
会议目录的输入框也从「语音识别」挪到了这里（它本来就是数据位置）。

### 4. 失败要弹窗，不能只是一行黄字

新增 App 级 `NoticeDialog`：纪要失败时弹出来，带上完整报错，并**直接给「打开日志文件夹」按钮**。
原来那行 `session.warning` 还留着（不冲突），但弹窗保证用户不会错过。

> 光说「失败了」而不给排查手段，等于没说 —— 这是这次改动的一条主线。

### 5. 通用版 `productName` 去掉后缀

`tauri.universal.conf.json` 里 `productName: "Robin (Universal)"` → `"Robin"`。
通用版是默认产品，不该带括号；只有特定版本（`Robin (CUDA)` / `Robin (Vulkan)`）才需要。

`identifier` **刻意没动**（仍是 `com.robin.desktop.universal`）——
它决定配置与会议数据落在哪个目录，改了会让已装的用户读不到自己的配置和历史。

### 验收

- `cargo test --lib` → **126 passed / 0 failed**（新增 14 条：日志脱敏 / 预览 / 文件名解析、
  `content` 数组形态、空正文提示、命令行还原、空纪要不算纪要）
- `cargo check --all-targets` → 0 warning / 0 error
- `npx tsc --noEmit` / `npm run build` → 通过
- 重建通用版 release exe，交用户实机验证（录音 + 导入两条路径都要走一遍）

---

## 2026-10-17（续）：用户第二轮实机反馈——四条

### 1. 手动生成纪要后侧栏不刷新

**现象**：第一次在详情页点「生成纪要」，纪要确实落盘了、详情页也看得到，
但侧栏历史列表里没有「纪要」标签，重启才出现。自动生成纪要没这个问题。

**根因**：`Sidebar` 的 `MeetingList` 不轮询也不订阅事件，只在 `historyVersion`
变化时重新 `listMeetings()`。而 `MeetingDetailView.summarize()` 成功后只 `load()`
了详情，没通知侧栏。自动那条路径会 `bumpHistory()`，所以只有手动路径漏了。

**修法**：`summarize()` / `retranscribe()` 成功后调 `session.refreshHistory()`。
后者也要调 —— 它会改变「未转写 / 未识别到人声」状态。

> 教训：侧栏刷新是靠**显式**递增版本号的，任何写操作都得记着叫一声。
> 以后新增写操作（比如批量导入），别忘了这一条。

### 2. 错误提示精简，按钮改为打开日志文件

用户原话：*「不要把所有内容都打印到桌面端，显示正常错误提示就行……
错误的时候按钮是直接打开对应的日志文件，而不是日志目录。」*

上一轮把 URL / 状态码 / 响应体都塞进了错误信息 —— 那对排查有用，但对用户是噪音。
现在分两层：

- **桌面端**：`status_hint()` 按状态码给一句可执行的话
  （400 请求被拒绝 / 401 认证失败 / 403 无权限 / 404 找不到接口 / 408 超时 /
  413 太长 / 422 模型名不对 / 429 限流或额度 / 5xx 服务端出错 / 其他 HTTP xxx）；
  `transport_hint()` 按 `reqwest::Error` 的类型给「超时 / 连不上 / 连接中断 / 其他网络错误」。
- **日志**：原始 URL、模型名、状态码、响应体前 1500 字符，一个不少。

新增命令 `open_log_file`（`Opener::open_path`）打开**当前日志文件**；
`reveal_log_folder` 保留在设置页（浏览历史日志的入口，用途不同）。

### 3. 转写 / 纪要要能人为中断

**ASR 这条最容易被做错**：`Command::output()` 会一直等到子进程退出，
把 async future 丢掉**停不掉一个正在推理的 exe**。所以改成
`spawn()` + `wait_with_output()`，登记 PID，取消时 `taskkill /F /PID`
（带 `CREATE_NO_WINDOW` —— 本程序是 GUI 子系统，直接起 taskkill 会闪黑框）。

**纪要**是纯 async + HTTP，`tokio::select!` 丢掉 future 就够，
在途请求与 map-reduce 的并发任务一起取消。

配套：

- `cancel::begin()` 在每个长任务入口清标记 —— 否则用户上次点过停止，这次一进来就被打断。
- `auto` 模式下**取消后不再试下一个后端**：取消导致的「失败」不是后端不可用，
  拿它去试下一个只会把「已中断」变成一个还在跑的新任务。
- 前端新增 `JobPhase = "cancelled"`。**中断 ≠ 失败**，侧栏和页面都用琥珀色说「已中断」，
  不是红色的「出错了」。
- 取消时**不写** `transcript.md` / `summary.md`，已有内容不会被覆盖。
- 录音页在「保存」阶段就能点停止：那时转写还没开始，前端记着标记，直接跳过转写。

> ⚠️ `cancel` 的单测必须串行。取消状态是进程级全局的，`cargo test` 默认并行跑，
> A 的 `begin()` 会把 B 刚 `request()` 的标记清掉 —— 表现为「明明取消了却还在等」，
> 第一次跑就踩到了。

### 4. 「未转写」和「未识别到人声」必须分开

**现象**：转写正常结束、但录音里没人声时，列表显示「未转写」。
用户以为转写根本没跑（其实跑完了，只是这段没说话）。

**修法**：索引新增 `transcribed`（转写**是否执行过**），与 `has_transcript`
（正文是否非空）分成两个字段。`SCHEMA_VERSION` 3 → 4（索引可重建，直接删表）。

判据是 `was_transcribed()` = `manifest.transcribe_secs.is_some() || 正文非空`。
**后半段不能省**：2026-10-15 之前清单里还没有 `transcribe_secs`，只看它的话
升级后所有老会议会集体变成「未转写」—— 那比原来的 bug 更糟。

界面：

- 侧栏：没跑过 → 琥珀色「未转写」；跑过但没文字 → 灰色「未识别」。
  （标签只有两个字是有意的：这一行还要塞来源、时间、时长，长了就换行，条目高度会不齐。）
- 详情页：两套空状态文案，后者明说「转写已经执行完，只是没有识别出任何文字」。
- 「生成纪要」按钮的禁用提示也分两种：「先转写才能生成纪要」/「这段录音没有识别到文字」。

### 验收

- `cargo test --lib` → **134 passed / 0 failed**（新增 8 条：取消串行、状态码归类、
  静音会议与老会议两条转写状态）
- `cargo check --all-targets` → 0 warning / 0 error
- `npx tsc --noEmit` / `npm run build` → 通过
- 重建通用版 release exe，交用户实机验证

---

## 2026-10-17（续 2）：错误归类不能只看状态码

用户问：*「你是如何分析大模型转写错误的，是对方返回的响应码么？我的 key 应该是对的，
但地址故意写错，返回的 403。」*

**这是一个真 bug，而且是用户发现的。**

上一轮的错误分类完全建立在 HTTP 状态码上：403 → 「无权限：这个 Key 没有访问该模型的权限」。
但**状态码不一定来自模型服务** —— 地址写错时，请求会落到 CDN、WAF、公司网关、
甚至一个普通网站上，它们照样返回 401 / 403 / 404 / 405。
于是用户的 Key 明明是对的，界面却告诉他「你没权限」，把人往完全错误的方向带。

**修法**：新增 `looks_like_api_error(响应体)`，认各家错误体的共同形状：

- OpenAI：`{"error": {"message": …, "type": …}}`
- Anthropic：`{"type": "error", "error": {...}}`
- 部分兼容实现：`{"error": "…"}`

`status_hint(status, api_like)` 的第二参数就来自它：

- `api_like = true` → 才敢说「API Key 无效 / 无权限」
- `api_like = false` → 一律指向**接口地址**（400 / 401 / 403 / 404 / 405 / 5xx / 未归类状态码都算）

**实测验证**（2026-10-17，真实请求）：

| 请求 | 状态码 | Content-Type | 响应体 | 判定 |
|---|---|---|---|---|
| `POST example.com/chat/completions` | 405 | text/html | `<html>…` | 地址不对 ✅ |
| `POST api.openai.com/v2/chat/completions` | 404 | (空) | (空) | 地址不对（少写 /v1）✅ |
| `POST api.openai.com/v1/chat/completions`（假 Key） | 401 | **text/plain** | `{"error":{…}}` | 认证失败 ✅ |

第三条是关键：**不能靠 Content-Type 判断** —— OpenAI 用 `text/plain` 返回 JSON。
只能看响应体形状；Content-Type 只写进日志辅助排查。

顺带补了两个漏网的：405（POST 到普通网站时最常见的返回）和「未归类状态码 + 不像模型接口」，
两者现在都指向地址问题。

**验收**：`cargo test --lib` → **136 passed**（新增 `recognizes_provider_error_bodies`
与 403/404/405/5xx 的双分支断言）。

---

## 2026-10-17（续 3）：日志噪音 + 纪要的三个体验问题

用户读了实际日志后提了四条，其中一条是「纪要第一次只出 34 字符，重试就好」。

### 1. ASR stderr 是纯噪音

用户原话：*「这种日志不用那么长，核心知道用到哪个引擎就行了，后边的我也看不懂啥意思啊，
是不是没有意义」* —— 确实没有。

实测一次 258 段的转写，stderr 原始 **50611 字符**：
每个 VAD 分段都打一遍 `[sensevoice] building graph … allocating graph … compute complete`。
日志里虽然已经截断到 1500 字符，仍然是一屏看不懂的东西。

**改法**：成功时**根本不记** stderr。「用了哪个引擎、哪块卡」已经由
`RunInfo` 落在「转写完成：后端=Vulkan · NVIDIA GeForce GTX 1060 分段=258 耗时=85.3s」。
完整 stderr 只在**失败**时记 —— 那时它是唯一的证据，而且错误信息里也会带上。

> 判断一条日志该不该留的标准：**它能不能回答一个具体的排查问题**。答不上就别记。

### 2. 「自动生成时只出 34 字符」—— 核实结论：不是我们的 bug

日志证据：

```
14:31:11 生成纪要：转写 4705 字符 → 1 块（并发 3 / 间隔 300ms / 提示词 281 字符）
14:31:11 纪要请求：… model=agnes-2.5-flash max_tokens=8192 提示词=4996 字符
14:31:17 纪要响应：200 OK 耗时 6.2s，正文 34 字符
14:32:07 纪要请求：… 提示词=4996 字符        ← 完全一致
14:32:29 纪要响应：200 OK 耗时 22.2s，正文 1610 字符
```

**输入完全一致，输出 34 vs 1610。** 而且转写内容是正经的现代汉语课程录音
（不是噪音），所以「三个小节全是无」也不是内容判断，就是模型抽风。
自动触发与手动点击走的是**同一个命令、同一段代码**，不存在「自动那条路径有问题」。

不过用户看到的是「跑完了但没有内容」，所以做了三件事：

1. `temperature` 0.2 → **0**。纪要要的是稳定复述，不需要发挥。
2. **日志补全**：以前只记「正文 34 字符」，看不到模型到底回了什么。
   现在记 `finish_reason` + 正文开头 200 字符（新增 `logging::snippet`）。
3. **短正文重试一次**：`looks_empty()` —— 转写 ≥ 1000 字符而纪要 < 80 字符时判定为空壳，
   重试一次并记 WARN（附首次返回的开头）。只重试一次，不循环：
   模型真觉得没内容可写，重试也救不回来。

### 3. 纪要开头有两行空行

`summary.md` 前两行是空的（`cat -A` 确认），模型在正文前带了 `\n\n`，
详情页是 `<pre>`，原样渲染出来就像「没顶格」。

**改法**：`write_summary` 落盘前 `trim()`；`history::get` 读的时候也 `trim()`
—— 这样磁盘上已有的老文件不用重写也能正常显示。

### 4. 加「复制纪要」按钮

纪要 tab 加「复制纪要」，和转写 tab 的「复制全文」对称。
`copied` 状态从 `boolean` 改成 `"" | "transcript" | "summary"`，
两个按钮各显各的「已复制」，不会串。

### 验收

- `cargo test --lib` → **139 passed**（新增 `snippet` 截断、`looks_empty` 三种情形、
  老纪要文件读回时 trim）
- `cargo check --all-targets` 0 warning / 0 error；`npx tsc --noEmit` 通过
- 重建通用版 release exe

---

## 2026-10-17（续 4）：DOCX 导出

### 决策：在后端按扩展名分流，而不是让前端传格式

`export_meeting(directory, target)` 的签名不变，格式由**目标路径的扩展名**决定。
好处：后端只认路径、不认前端的按钮，以后 CLI 或别的入口也能复用；
坏处：扩展名猜错时会导错格式（所以 UI 用固定后缀的保存对话框兜住）。

### 踩到的两个坑

**1. 共用 numbering 会让两篇列表连号**

「待办事项」1、2 和「待确认事项」1 如果共用一份 numbering，Word 会一直往后数，
第二篇变成 3、4。所以 `ListStyles::open()` 每开一篇列表就发一套新编号。

验证方式很土但有效：解包 docx，数 `<w:numId>` 有几组。实测两组（2 和 3），符合预期。

**2. 标题层级算错一位**

```rust
let level = 1 + line.chars().take_while(|c| *c == '#').count(); // 错：## → 3
```

`##` 被当成三级标题。测试里先断言了期望值，一跑就暴露了。

### 其它实现要点

- `docx-rs` 用 `--no-default-features`：默认特性会拉 image 相关的 crate，
  我们只导出文字，用不上。
- 样式用 Word 内置 style id（`Heading 1` / `Heading 2`），导航窗格才认得出层级；
  不自定义样式的话 Word 会用内置的蓝色 Calibri，中文标题还会掉回默认宋体。
  中文字体必须单独指定 `eastAsia`，`ascii`/`hAnsi` 只影响西文字符。
- 只解析纪要用得上的 markdown 形态（`#`～`###`、`-`/`*`、`1.`、`**加粗**`）。
  纪要格式由提示词固定，做通用渲染器不划算也没必要。
- 元信息抽成 `history::export_meta() -> Vec<(&str, String)>`，
  Markdown 与 Word 共用 —— 否则两种格式迟早各说一套。

### 界面：显式菜单而不是靠保存对话框的过滤器

如果只改保存对话框的 `filters`，用户要「切过滤器 + 改后缀」两步，
很容易导出一个后缀和内容不一致的文件。所以在 `导出` 按钮下做了显式二选一，
保存对话框里只放当前那一种过滤器和对应的默认后缀。

### 验收

- `cargo test --lib` → **147 passed**（新增 DOCX 冒烟测试 4 条：
  产物是合法 ZIP 且含必需部件；空纪要 / 空转写也能导出；扩展名分流正确；
  markdown 解析覆盖标题/列表/段落）
- 手工解包核对：样式、中文字体、两组列表编号
- `npx tsc --noEmit` 通过；重建通用版 release exe

---

## 2026-10-18：长音频分段提取必然失败 —— 输出上限写死 1024

用户报：近 3 小时、五六万字转写，生成纪要时报
`第 6/10 段关键信息提取失败：模型输出被长度上限截断，没有留下正文`。

### 根因：不是上下文，是我写死的 `MAP_MAX_TOKENS = 1024`

用户的猜测完全正确。查了 Agnes 2.5 Flash 的文档：

| 项 | 值 |
|---|---|
| 上下文窗口 | 512K |
| 最大输出 | 65.5K |
| 文档原话 | 「推理模型可能在输出回答正文前消耗一部分输出预算」 |

五六万字转写约 4 万 token，512K 上下文绰绰有余。真正的瓶颈是**分段提取的输出上限 1024**：
会「先想后说」的模型把 token 全花在推理上，正文一个字没留下，
而 `finish_reason` 仍然是 `length` —— 于是被判定成「输出被截断」。
同一个值在最终成文那一步是 8192，两套写死的常量，本身就是隐患。

### 四处改动

1. **输出上限做成参数** `config.summary_max_tokens`（默认 8192，下限保护 256）。
   分段提取与最终成文共用。设置页放在「大模型服务 → 单次输出上限」。
2. **单段失败不再拖垮整份纪要**。原来 `Some(Ok(Err(_))) => return Err(_)` ——
   10 段里 9 段成功、第 10 段抽一次风，整份纪要直接丢掉，3 小时白跑。
   现在：先原样重试一次；仍失败就记 WARN 跳过，只有**全部**段都失败才报错。
3. **汇总阶段加输入上界**。片段要点全堆进最终请求，段数一多就可能撑爆上下文。
   新增 `condense()`：总量超过 24000 字符就按每 4 段一轮合并压短，循环到达标。
   正常 10 段（约 15000 字符）不触发，只有几十段的超长音频才多跑一轮。
4. **报错文案指向可调的参数**：「模型输出被上限截断（当前上限 1024 token），
   请到「设置 → 单次输出上限」把它调大」—— 而不是让人去换模型。

### 关于「10 段是不是固定值」

不是。段数 = 内容长度 ÷ `CHUNK_SIZE`（6000 字符），五六万字 ≈ 10 段，一万多字 ≈ 2 段。
6000 个汉字约 4000～6000 token 输入，现代模型的上下文都放得下。

### 顺手修的

`摘要并发数` / `请求间隔` 原来错放在「语音识别」区块下 —— 它们管的是大模型请求，
跟 ASR 没关系。随新参数一起挪到「大模型服务」。

### 验收

- `cargo test --lib` → **149 passed**（新增：报错文案要带当前上限与设置项名；
  `merge_prompt` 不丢内容）
- `cargo check --all-targets` 0 warning / 0 error；`npx tsc --noEmit` 通过
- 重新打包安装包

### 追加（同日）：从「跳过失败段」改成「劈半重试」

第一版的做法是「重试一次 → 仍失败就跳过这一段」。用户立刻指出：

> 可是某一段丢失了 不就少信息了吗 这也是不妥的

**他是对的。** 跳过 = 纪要里少一块内容，而用户完全不知道 ——
这比报错更糟：报错至少会让人重跑，静默丢内容会让人拿着残缺的纪要去做决策。

改成 **`extract_chunk()` 递归劈半**：整段失败就劈成两半分别试，
再失败再劈（6000 → 3000 → 1500 → 750），`MIN_SPLIT_CHARS = 800` 兜底防无限递归。
劈到最小粒度仍失败才计数，并且**在纪要末尾明确标注**：

```
> ⚠️ 有 N 处内容未能提取，本纪要可能不完整。详情见日志。
```

只有**全部**段都失败才整个报错。

### 关于「输出为什么会被截断」的澄清

用户问：*「输出理论上是总结性质的，不会超过这么多字符，也不应该超过 8192 吧」*

**对。** 6000 字符输入 → 几百字要点输出，8192 token 远远够。
1024 那次失败**不是因为内容太长**，而是模型把 1024 全花在推理上，
正文一个字没留下、`finish_reason` 却是 `length`。

所以真正的修法是两层：给足预算（8192）+ 万一还是失败就劈半。
`split_in_half` 有两个单测守着：拼回去不能丢字、不能把一行劈成两截。

---

## AVX2 引擎（2026-10-19）

**背景**：排查「Fun-ASR-Nano 为什么这么慢」时发现，慢的不是模型，而是官方的
**通用 CPU 构建**（`windows-x64.zip` 里的 1.5 MB exe）：同一段 183 秒音频，
通用构建要 40 多秒，AVX2 构建只要 10 秒。官方另有一个 `windows-x64-avx2.zip`，
但默认包没带。

**为什么默认用 AVX2**：

- 183 秒音频：AVX2 **10.0s**，Intel 核显 Vulkan **9.6s** —— 基本持平，且不依赖显卡驱动。
- 通用 CPU 构建慢 4~5 倍，作为兜底仍然保留。
- 不支持的 CPU 上直接跳过 AVX2（AVX2 指令会触发非法指令，不能靠「试一次失败」）。

**打包**：所有变体都带 `llama-funasr-sensevoice-avx2.exe`（约 1.7 MB），
`auto` 顺序 **AVX2 → CUDA → Vulkan → CPU**；设置页在 CPU 不支持时不显示 AVX2。

**顺带纠正**：之前「Vulkan 21.1s / CPU 106.1s」里的 CPU 是通用构建，
不能代表 AVX2；「Nano 比 SenseVoice 慢 4 倍」也主要是构建差异，不是模型差异。

---

## 显卡这条路走完并关闭（2026-10-21）

**背景**：`Backend` 枚举里一直挂着 `Cuda`，注释写着「将来接大模型时不用改类型」；
`docs/TODO.md` 第 15 条也还挂着「按 sm_61 自己重建 CUDA 引擎」。既然手上有台 GTX 1060 6 GB，
就把这条路一次走完，不留「说不定能快」的悬念。

**怎么做的**（细节在 [`CUDA实测记录.md`](CUDA实测记录.md)）：

- 下官方 `win-x64-cuda` 预编译包（568 MB，10 段 Range 并行下载从 224 KB/s 提到 ~7 MB/s）；
- 补 cuDNN 9.8（系统已有）与 **CUDA 12.8 的 cudart** —— 这是最坑的一步：
  ORT 只报 `Error 127 / no dependency issue could be determined`，
  实际是 CUDA 12.4 的 `cudart64_12.dll` 缺 `cudaLibraryLoadData` 等四个导出。
  用 `pefile` 比对 import/export 才查出来，换成 `nvidia-cuda-runtime-cu12==12.8.90` 的 DLL 就好了；
- 先用 CLI 验证 provider 真的生效（`sherpa-onnx-offline.exe --provider=cuda`），
  再改 Rust 侧 provider 跑同一段音频。

**结果**：两个引擎都更慢。

| 引擎 | CPU | CUDA（1060） |
|---|---|---|
| SenseVoice int8 | 9.3 s | 17.6 s |
| Qwen3-ASR 0.6B int8 | 61~86 s | 147.9 s |

**为什么**（不是「显卡太弱」这么笼统）：

1. batch=1 的自回归解码，每步是 1×hidden 的矩阵-向量乘，GPU 的并行度用不上；
2. int8 权重在 CUDA EP 上没有原生加速（Pascal 无 tensor core），实际反量化成 fp32 再算，
   显存流量翻几倍，1060 的 192 GB/s 全花在搬权重；
3. VAD 把音频切成 30 秒一段，每段一次 stream/拷贝/kernel 启动 —— 固定开销从 CPU 的
   1.2 s/段 涨到 3.7 s/段。**段越碎越吃亏，而会议录音天生是碎的。**

顺带也否掉「加线程」：6 线程比 4 线程慢三成（内存带宽受限）。

**决定**：

- 不做 CUDA / Vulkan / DirectML，安装包只发单一 CPU 版；
- `Backend` 枚举删到只剩 `Cpu`，并在 doc 注释里写上实测数字与「别再往里加变体」；
- 配置里的 `asr_backend`、`AsrInfo.backend_setting` / `available_backends` 一并删掉
  —— 它们恒为 `auto`，是四变体时代的残留；
- 真正的提速方向改成 **两段式精修**（SenseVoice 全稿 + 只用 Qwen3 改中英混说的段），
  见 `docs/TODO.md` 第 18 条。

**留下的教训**：`docs/CUDA实测记录.md` 里有完整的复现步骤和踩坑，
包括「CLI 不分段所以数字比 App 好看，不能直接对比」这种容易自我欺骗的地方。
