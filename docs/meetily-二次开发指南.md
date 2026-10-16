# Meetily 二次开发指南 —— 去引擎 · 换 FunASR · 协议与功能裁剪

> 基于对 `Zackriya-Solutions/meetily` 仓库 **v0.4.1** 的完整源码阅读（本地 shallow clone 一份即可，见文末上游地址）。
> 目的：指导你自己开发一个同类项目 —— 保留它的 UI/音频/存储/摘要，**换掉 ASR 引擎为 FunASR**。

---

## 0. 结论速览（TL;DR）

| 问题 | 结论 |
|---|---|
| 开源协议 | **MIT License** (c) 2024 Zackriya Solutions —— 可改、可分发、**可商用、可闭源** |
| 语言 | Rust（后端 ~49K 行）+ TypeScript/React（前端 ~32K 行），Tauri 2.x 混合桌面应用 |
| 换引擎难度 | **低**。已有 `TranscriptionProvider` trait 抽象，加一个 provider 即可 |
| 要动的核心文件 | **4 个**（详见 §5.4），新增 1 个模块 |
| FunASR 逐段延迟 | 实测 **模型加载 0.4s + 推理 22~29× 实时**（Intel 核显 Vulkan），完全够实时 |
| 繁体问题 | 换 FunASR 后**天然消失**（SenseVoice 输出简体） |
| PRO 付费功能 | 社区版代码里**没有任何授权校验/功能开关**，不存在"破解"，直接自己实现即可 |
| 冗余可删代码 | 约 **200KB+ 死代码**（含 104KB 的 `lib_old_complex.rs`）+ 整个 Python 遗留后端 |

---

## 1. 项目概况

- **仓库**：`https://github.com/Zackriya-Solutions/meetily`（实际仓库名 `meeting-minutes`）
- **版本**：v0.4.1（`git log` 显示 `Release v0.4.1`）
- **体积**：shallow clone 后 85MB / 537 文件（其中 `docs/` 占 34MB，全是截图）
- **协议**：MIT（见 §6）

### 1.1 语言与代码规模

| 语言 | 文件数 | 行数 | 用途 |
|---|---:|---:|---|
| Rust (`.rs`) | 147 | ~49,100 | Tauri 后端：音频、转写、存储、摘要 |
| TypeScript (`.tsx`) | 121 | ~23,600 | React UI |
| TypeScript (`.ts`) | 59 | ~8,300 | 前端逻辑/服务层 |
| Shell / PowerShell | 23 | ~8,700 | 构建脚本 |
| Markdown | 27 | ~3,450 | 文档 |

> 另有 `backend/`（891KB）是**已归档、不再支持的 Python/FastAPI 后端**，`CLAUDE.md` 明确写着"不要用于新开发"。

---

## 2. 技术栈

```
桌面框架    Tauri 2.x (Rust) + Next.js 14 + React 18 + TypeScript
样式/UI     Tailwind CSS + shadcn/ui (Radix) + lucide-react + framer-motion
富文本      BlockNote 0.36 / Tiptap / Remirror  ← 摘要编辑器
数据库      SQLite (sqlx, runtime-tokio)
音频采集    cpal + WASAPI(Windows) / ScreenCaptureKit(macOS) / ALSA(Linux)
音频处理    ring buffer 混音 + RMS ducking + VAD
ASR         whisper-rs 0.13.2 (whisper.cpp) + ort 2.0 (ONNX, Parakeet)
本地 LLM    llama-helper 独立进程（llama-cpp-2, 同 Cargo workspace 成员）
云端 LLM    Ollama / OpenAI / Anthropic / Groq / OpenRouter
打包        Tauri bundle: msi/nsis/deb/appimage/dmg/app
副作用进程  externalBin: llama-helper, ffmpeg
```

### 2.1 Cargo Workspace 结构

```toml
# 根 Cargo.toml
[workspace]
members = ["frontend/src-tauri", "llama-helper"]
```

- `frontend/src-tauri` —— 主应用（Tauri 后端）
- `llama-helper` —— 本地 LLM 推理的独立可执行文件（sidecar 模式）

### 2.2 Git Submodule

```
backend/whisper.cpp → https://github.com/Zackriya-Solutions/whisper.cpp (branch: develop)
```
> **这是他们 fork 的 whisper.cpp**。换掉 Whisper 后这个 submodule 可以直接移除。

---

## 3. 项目组织结构

```
meetily/
├── Cargo.toml                  # workspace 根
├── CLAUDE.md                   # ★ 官方架构说明（17KB，强烈建议先读）
├── LICENSE.md                  # MIT
├── README.md
├── docs/                       # 34MB，截图 + 架构文档
│   ├── architecture.md
│   └── GPU_ACCELERATION.md
├── backend/                    # ⚠️ 已归档的 Python/FastAPI，可删
│   └── whisper.cpp/            # ⚠️ submodule，可删
├── llama-helper/               # 本地 LLM sidecar
├── scripts/
└── frontend/
    ├── package.json
    ├── src/                    # React 前端
    │   ├── app/                # Next.js 路由（page / settings / meeting-details / notes）
    │   ├── components/         # UI 组件（~60 个）
    │   ├── services/           # 前端服务层（config/recording/transcript/storage...）
    │   ├── contexts/ hooks/ types/ lib/
    │   └── ...
    └── src-tauri/              # ★ Rust 后端
        ├── Cargo.toml
        ├── tauri.conf.json     # 打包配置
        ├── templates/*.json    # 6 个摘要模板（打包资源）
        ├── binaries/           # ffmpeg / llama-helper 可执行
        └── src/
            ├── lib.rs                    # ★ 入口：模块声明 + 命令注册
            ├── config.rs                 # 默认模型常量
            ├── state.rs / utils.rs / tray.rs / onboarding.rs
            ├── lib_old_complex.rs        # ⚠️ 104KB 死代码，可删
            ├── audio/                    # ★ 音频 + 转写
            │   ├── pipeline.rs           #   混音 + VAD
            │   ├── recording_manager.rs  #   录音编排
            │   ├── devices/              #   设备枚举（platform/windows|macos|linux）
            │   ├── capture/              #   麦克风/系统音频采集
            │   ├── transcription/        # ★★ 引擎抽象层（换引擎的地方）
            │   │   ├── provider.rs       #      trait 定义
            │   │   ├── whisper_provider.rs
            │   │   ├── parakeet_provider.rs
            │   │   ├── engine.rs         #      引擎选择/初始化
            │   │   └── worker.rs         #      逐块转写驱动
            │   ├── stt.rs                # ⚠️ 孤儿文件（pyannote 说话人分离），不参与编译
            │   ├── core-old.rs           # ⚠️ 死代码
            │   ├── import.rs / retranscription.rs
            │   └── ...
            ├── audio_v2/                 # 实验性新版（69KB），可评估删除
            ├── whisper_engine/           # Whisper 引擎实现（157KB）
            ├── parakeet_engine/          # Parakeet 引擎实现（124KB）
            ├── summary/                  # ★ 摘要层（328KB）
            │   ├── service.rs / processor.rs / llm_client.rs
            │   ├── templates/            #   模板加载器
            │   └── summary_engine/       #   本地 LLM sidecar 封装
            ├── database/                 # SQLite + repositories
            ├── api/                      # 前后端配置 API
            ├── ollama/ openai/ anthropic/ groq/ openrouter/   # LLM 客户端
            ├── analytics/                # PostHog 埋点
            └── notifications/
```

---

## 4. 核心架构

### 4.1 三层结构

```
┌─────────────────────────────────────────────────────────────┐
│  前端 (Next.js + React)                                      │
│    UI 组件 ←→ services ←→ Tauri invoke()                     │
└──────────────────────┬──────────────────────────────────────┘
                       │  Tauri Commands (前端→Rust) / Events (Rust→前端)
┌──────────────────────▼──────────────────────────────────────┐
│  Rust 核心 (Tauri)                                           │
│  ┌────────────┐  ┌──────────────┐  ┌───────────────┐        │
│  │ audio/     │→ │ transcription│→ │ summary/      │        │
│  │ 采集+混音  │  │ 引擎抽象层   │  │ 模板+LLM      │        │
│  │ +VAD       │  │ ★换这里★     │  │               │        │
│  └────────────┘  └──────────────┘  └───────────────┘        │
│         ↓                ↓                  ↓               │
│  ┌─────────────────────────────────────────────────┐        │
│  │  database/  (SQLite: meetings/transcripts/...)  │        │
│  └─────────────────────────────────────────────────┘        │
└─────────────────────────────────────────────────────────────┘
```

### 4.2 音频管线（关键理解）

`audio/pipeline.rs` 有**两条并行路径**：

```
原始音频（麦克风 + 系统声）
        ↓
   Audio Pipeline Manager
        ├──→ 录音路径：RMS ducking 混音 → RecordingSaver → WAV
        └──→ 转写路径：VAD 过滤 → 只把「有语音的片段」送去转写
```

**重要**：送去转写的 chunk **已经过 VAD 过滤**，本身就是语音段。
→ 所以换 FunASR 时**不需要**再开 FunASR 自带的 VAD。

### 4.3 转写引擎抽象层（★★★ 换引擎的核心）

这是整个改造的关键。项目已经做好了可插拔抽象：

**① trait 定义** —— `audio/transcription/provider.rs`

```rust
#[async_trait]
pub trait TranscriptionProvider: Send + Sync {
    /// audio: 16kHz mono f32
    async fn transcribe(
        &self,
        audio: Vec<f32>,
        language: Option<String>,
    ) -> Result<TranscriptResult, TranscriptionError>;

    async fn is_model_loaded(&self) -> bool;
    async fn get_current_model(&self) -> Option<String>;
    fn provider_name(&self) -> &'static str;
}

pub struct TranscriptResult {
    pub text: String,
    pub confidence: Option<f32>,
    pub is_partial: bool,
}
```

**② 引擎枚举** —— `audio/transcription/engine.rs`

```rust
pub enum TranscriptionEngine {
    Whisper(Arc<WhisperEngine>),
    Parakeet(Arc<ParakeetEngine>),
    Provider(Arc<dyn TranscriptionProvider>),   // ← 新引擎走这条
}
```

**③ 选择逻辑**（按配置里的 `provider` 字符串分发）

```rust
// engine.rs  get_or_init_transcription_engine()
match config.provider.as_str() {
    "parakeet"       => { /* 取全局 ParakeetEngine */ }
    "localWhisper" | _ => { /* 初始化 Whisper */ }
}
```

**④ 逐块驱动** —— `audio/transcription/worker.rs`

- `NUM_WORKERS = 1`（串行，保证时间顺序）
- 每块：重采样到 16kHz → 调 provider → 发 `transcript-update` 事件

### 4.4 摘要层

`summary/` 模块：
- `service.rs` —— 摘要编排（含分块、缓存指纹）
- `processor.rs` —— 提示词组装
- `llm_client.rs` —— 统一 LLM 客户端（Ollama/OpenAI/Anthropic/Groq/OpenRouter）
- `templates/` —— **模板机制**：`defaults.rs` 内嵌 2 个 + `loader.rs` 支持从 `templates/*.json` 和用户目录加载

**模板格式**（`templates/standard_meeting.json`）：

```json
{
  "name": "Standard Meeting Notes",
  "description": "...",
  "sections": [
    { "title": "Summary", "instruction": "...", "format": "paragraph" },
    { "title": "Action Items", "instruction": "...", "format": "list",
      "item_format": "| **Owner** | Task | Due | ... |" }
  ]
}
```

### 4.5 前后端通信

- **命令**（前端→Rust）：`invoke('start_recording', {...})`
- **事件**（Rust→前端）：`app.emit("transcript-update", {...})`
- 注册处：`lib.rs` 的 `tauri::generate_handler![...]`（一长串命令列表）

---

## 5. 引擎替换方案：去掉 Whisper/Parakeet，换成 FunASR

### 5.1 为什么可行

| 顾虑 | 实际情况 |
|---|---|
| "meetily 是流式，FunASR 是离线" | ❌ 不成立。meetily **不是**真流式，它是**按 VAD 切段、逐段调模型** |
| "每段都要重新加载模型太慢" | ❌ 实测**模型加载仅 0.4 秒** |
| "FunASR 需要自己的 VAD" | ✅ 不需要，管线已做 VAD |

### 5.2 实测延迟数据

环境：Intel 核显 Vulkan，SenseVoice-small-q8，16kHz 中文语音

| 片段长度 | 总耗时 | 推理 | 固定开销 |
|---|---:|---:|---:|
| 10s | 0.97s | 0.46s | ~0.51s |
| 20s | 1.18s | 0.75s | ~0.43s |
| 40s | 1.75s | 1.38s | ~0.37s |

- **模型加载 ≈ 0.4s**，**推理 ≈ 22~29× 实时**
- 15 秒语音 → **约 1.1 秒**出结果，可满足准实时

### 5.3 实现：`FunasrProvider`

新增 `frontend/src-tauri/src/audio/transcription/funasr_provider.rs`：

```rust
// audio/transcription/funasr_provider.rs
use super::provider::{TranscriptionError, TranscriptionProvider, TranscriptResult};
use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;

pub struct FunasrProvider {
    state: Arc<RwLock<FunasrState>>,
    exe: PathBuf,      // runtime/funasr/llama-funasr-sensevoice-gpu.exe
    model: PathBuf,    // models/funasr/sensevoice-small-q8.gguf
    backend: String,   // "vulkan" | "cuda" | "cpu"
}

struct FunasrState { model_loaded: bool }

#[async_trait]
impl TranscriptionProvider for FunasrProvider {
    async fn transcribe(
        &self,
        audio: Vec<f32>,
        _language: Option<String>,     // SenseVoice 自动识别语言，忽略
    ) -> Result<TranscriptResult, TranscriptionError> {
        if audio.len() < 1600 {
            return Err(TranscriptionError::AudioTooShort {
                samples: audio.len(), minimum: 1600,
            });
        }

        // 1) f32(16k) → 临时 WAV（16bit mono）
        let wav = write_temp_wav_16k_mono(&audio)
            .map_err(|e| TranscriptionError::EngineFailed(e.to_string()))?;

        // 2) 调 FunASR 可执行文件（注意：不加 --vad，chunk 已是语音）
        let mut cmd = tokio::process::Command::new(&self.exe);
        cmd.args([
            "-m", self.model.to_str().unwrap(),
            "-a", wav.to_str().unwrap(),
            "--srt",
        ]);
        if self.backend != "cpu" {
            cmd.args(["--backend", &self.backend]);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);   // 不弹黑窗
        }

        let out = cmd.output().await
            .map_err(|e| TranscriptionError::EngineFailed(e.to_string()))?;
        if !out.status.success() {
            return Err(TranscriptionError::EngineFailed(
                String::from_utf8_lossy(&out.stderr).to_string()));
        }

        // 3) 解析 SRT → 纯文本（复用你自己已写好的 parse_srt）
        let text = parse_srt_to_text(&String::from_utf8_lossy(&out.stdout));
        let _ = std::fs::remove_file(&wav);

        Ok(TranscriptResult { text, confidence: None, is_partial: false })
    }

    async fn is_model_loaded(&self) -> bool { self.state.read().await.model_loaded }
    async fn get_current_model(&self) -> Option<String> {
        self.model.file_stem().map(|s| s.to_string_lossy().to_string())
    }
    fn provider_name(&self) -> &'static str { "FunASR" }
}
```

**关于"每次 spawn 进程"的性能优化选项**：
- **方案 A（简单）**：每块 spawn 一次，接受 0.4s 固定开销 —— 已够用
- **方案 B（进阶）**：仿照 `llama-helper` 的 sidecar 模式，做一个**常驻 FunASR 进程**，通过 stdin/stdout 或本地 socket 传音频，消除重复加载

### 5.4 需要改动的文件清单（共 5 处）

| # | 文件 | 改动 |
|---|---|---|
| 1 | `audio/transcription/funasr_provider.rs` | **新建**：实现 `FunasrProvider` |
| 2 | `audio/transcription/mod.rs` | 加 `pub mod funasr_provider;` + `pub use funasr_provider::FunasrProvider;` |
| 3 | `audio/transcription/engine.rs` | 在 `validate_transcription_model_ready()` 和 `get_or_init_transcription_engine()` 两个 `match` 里各加一个 `"funasr" => {...}` 分支 |
| 4 | `src/lib.rs` | ① 模块声明区加 `pub mod funasr_engine;`（若单开模块）② `generate_handler!` 里注册 FunASR 命令 |
| 5 | 前端 `components/TranscriptSettings.tsx` | `<Select>` 里加一项 `<SelectItem value="funasr">🚀 FunASR (中文推荐)</SelectItem>`；`provider` 联合类型加 `'funasr'` |

> **可选**：删除 `whisper_engine/`、`parakeet_engine/`、`backend/whisper.cpp` submodule、Cargo 里的 `whisper-rs` / `ort` 依赖。

### 5.5 打包要点

`tauri.conf.json` 的 `bundle` 段需要：

```jsonc
"resources": [
    "templates/*.json",
    "runtime/funasr/*.exe",        // 新增：FunASR 可执行文件
    "models/funasr/*.gguf"          // 新增：模型（注意：sensevoice 254MB，会显著增大安装包）
],
"externalBin": [
    "binaries/llama-helper",
    "binaries/ffmpeg"
]
```

> **建议**：模型不要打进安装包，改为**首次运行时按需下载**（社区版已有完整的模型下载器：`WhisperModelManager` / `ParakeetModelManager`，可照抄）。

---

## 6. 开源协议分析

**LICENSE.md**：

```
MIT License
Copyright (c) 2024 Zackriya Solutions
```

MIT 授予的权利（原文）：

> Permission is hereby granted, free of charge, ... to deal in the Software without restriction, including without limitation the rights to **use, copy, modify, merge, publish, distribute, sublicense, and/or sell** copies of the Software...

### 6.1 你可以做什么

| 行为 | 是否允许 |
|---|---|
| Fork、修改源码 | ✅ |
| 去掉/替换任何功能 | ✅ |
| 自用、公司内用 | ✅ |
| **闭源分发** | ✅ |
| **商业售卖** | ✅ |
| 改名、换 Logo 发布 | ✅ |

### 6.2 唯一义务

> The above copyright notice and this permission notice shall be **included in all copies or substantial portions of the Software.**

即：**保留原始的版权声明和许可声明**。实践上：
- 在项目里保留一份 `LICENSE.md`（含原版权行）
- 或在「关于」页面/README 里注明 "Based on Meetily (MIT), Copyright (c) 2024 Zackriya Solutions"

### 6.3 注意事项

- MIT 只覆盖**代码**。仓库里用到的**第三方模型**（Whisper/Parakeet/FunASR 模型权重）各有自己的协议，商用前需单独确认。
- 仓库里 `docs/` 的截图、Logo 属于品牌资产，MIT 的惯例覆盖范围有争议 —— **建议不要沿用它的 Logo 和名称**，自己起个名字。
- 它 fork 的 `whisper.cpp` submodule 本身也是 MIT。

---

## 7. PRO 付费功能 → 能否免费做出来

### 7.1 关键发现：社区版没有任何授权校验

我全仓库搜索了 `pro / premium / subscription / license_key / activation / feature_flag / paywall / trial`：

- **Rust 后端**：只有 `api.rs` 里几个 `license_key: String` 字段，属于 **用户资料（Profile）结构体**，**没有任何校验逻辑**
- **前端**：完全没有付费/升级相关代码

→ **结论：不存在"破解"一说。** PRO 是"另一套代码库"（README 原文：*Built on a different codebase*），PRO 的代码根本不在这个仓库里。你要做的是**自己实现**这些功能，而 MIT 完全允许。

### 7.2 逐项可行性

| PRO 功能 | 社区版现状 | 自研难度 | 备注 |
|---|---|---|---|
| **更高转写准确率** | Whisper/Parakeet | ⭐ 已解决 | **换 FunASR 即达成**，中文更强 |
| **自定义摘要模板** | ✅ **已有** | ⭐ | `templates/*.json` + loader 已支持自定义目录 |
| **Markdown 导出** | ✅ **已有** | — | BlockNote → Markdown 已有 |
| **PDF / DOCX 导出** | ❌ 无 | ⭐⭐ | 前端 `jspdf`/`docx` 库，或 Rust `printpdf`/`docx-rs` |
| **说话人分离（Diarization）** | ❌ 无（`stt.rs` 里的 pyannote 代码是**死代码**，不编译） | ⭐⭐ | **FunASR 自带 cam++ 说话人分离**，可直接用 |
| **自动检测并加入会议** | ❌ 无 | ⭐⭐⭐⭐ | 需 OS 级会议窗口/日历监听，最难 |
| **与会议对话（Chat）** | ❌ 无 | ⭐⭐ | 转写 + LLM 问答，纯软件 |
| **日历集成** | ❌ 无 | ⭐⭐⭐ | 需对接 Google/Outlook Calendar API |
| **自托管部署 / GDPR 审计** | N/A | — | 桌面应用不需要 |
| **优先支持** | N/A | — | 商业服务，非代码 |

### 7.3 建议优先级

1. **换 FunASR**（同时解决准确率 + 简体）—— 最高性价比
2. **说话人分离**（借 FunASR cam++）—— 技术复用度高
3. **PDF/DOCX 导出** —— 纯前端库，1~2 天
4. **Chat with meetings** —— 转写已存 SQLite，加个问答接口
5. 日历/自动入会 —— 除非强需求，否则不做

---

## 8. 冗余功能裁剪清单

对照你的实际需求（**中文会议录音 → 转写 → 摘要**），以下可以删：

### 8.1 死代码（直接删，无风险）

| 路径 | 大小 | 说明 |
|---|---:|---|
| `frontend/src-tauri/src/lib_old_complex.rs` | 104KB | 旧版 lib.rs 备份，未引用 |
| `frontend/src-tauri/src/audio/stt.rs` | — | 孤儿文件（pyannote/deepgram/candle），**未在 mod 中声明，不参与编译** |
| `frontend/src-tauri/src/audio/core-old.rs` | — | 旧版音频核心 |
| `backend/`（整个目录） | 891KB | 已归档 Python/FastAPI 后端 |
| `backend/whisper.cpp` submodule | — | fork 的 whisper.cpp |
| `docs/`（图片） | 34MB | 官方截图，打包时不必带 |

### 8.2 功能模块（按需删）

| 模块 | 建议 | 理由 |
|---|---|---|
| `whisper_engine/`（157KB）+ `whisper-rs` 依赖 | **删** | 已被 FunASR 替代 |
| `parakeet_engine/`（124KB）+ `ort` 依赖 | **删**（或保留作英文备用） | 同上 |
| `audio_v2/`（69KB） | 评估后删 | 实验性新版，与 `audio/` 功能重叠 |
| `analytics/`（PostHog 埋点） | **删** | 隐私 + 你的场景不需要 |
| 云端 STT provider（deepgram/elevenLabs/groq/openai） | 删前端选项 | 只留本地 FunASR |
| 多 LLM provider（anthropic/groq/openrouter） | 留 1~2 个 | 只留你在用的（如 OpenAI 兼容端点） |
| `tray.rs`（系统托盘） | 可留 | 体验功能，按喜好 |
| OTA 更新（`tauri-plugin-updater` + 更新公钥） | 删 | 指向它的 GitHub Release，你要自己发布 |
| `onboarding.rs`（引导流程） | 可留/可简化 | 首次使用体验 |
| `BluetoothPlaybackWarning` 等设备提示 | 可留 | 与蓝牙设备兼容性有关 |
| 跨平台音频代码（`devices/platform/macos.rs`、`linux.rs`） | **仅 Windows 则可删** | 大幅减少编译复杂度 |
| `BlockNote`/`Tiptap`/`Remirror` 富文本编辑器 | 可简化为 Markdown 文本框 | 依赖很重，若不需要所见即所得 |

### 8.3 前端组件可精简项

`components/` 下约 60 个组件中，以下对你的场景大概率冗余：
- `DatabaseImport/`（数据库导入）
- `ImportAudio/`（导入外部音频）—— 除非你要这个功能
- `WhisperModelManager.tsx` / `ParakeetModelManager.tsx` —— 换成 FunASR 模型管理
- `AnalyticsConsentSwitch.tsx` / `AnalyticsDataModal.tsx` / `AnalyticsProvider.tsx`
- `TranscriptRecovery/`（转写恢复）—— 视需要

---

## 9. 开发路线图建议

```
阶段 0：环境准备（0.5 天）
  ├─ 安装 Node 18+ / pnpm、Rust 1.77+、VS Build Tools (C++)
  ├─ pnpm install
  └─ 跑通原版：pnpm run tauri:dev

阶段 1：换引擎（2~3 天）★ 核心
  ├─ 新建 funasr_provider.rs，实现 trait
  ├─ 改 engine.rs / mod.rs / lib.rs 接线
  ├─ 前端加 provider 选项
  ├─ 把 FunASR exe + 模型放到 resources，改 tauri.conf.json
  └─ 验证：录一段中文，看实时转写是否出简体

阶段 2：裁剪（1 天）
  ├─ 删 §8.1 死代码
  ├─ 删 whisper/parakeet 引擎与依赖
  └─ 精简 provider 列表

阶段 3：PRO 功能自研（按优先级）
  ├─ 说话人分离（FunASR cam++）
  ├─ PDF/DOCX 导出
  └─ Chat with meetings

阶段 4：打包发布
  ├─ 改 productName / identifier / 图标（勿沿用原品牌）
  ├─ 模型改为按需下载
  └─ 保留 MIT 版权声明
```

---

## 10. 附：关键文件索引

| 目的 | 文件 |
|---|---|
| 官方架构说明（**先读这个**） | `CLAUDE.md` |
| Tauri 入口 / 命令注册 | `frontend/src-tauri/src/lib.rs` |
| **引擎 trait 定义** | `frontend/src-tauri/src/audio/transcription/provider.rs` |
| **引擎选择逻辑** | `frontend/src-tauri/src/audio/transcription/engine.rs` |
| **逐块转写驱动** | `frontend/src-tauri/src/audio/transcription/worker.rs` |
| Whisper provider 参考实现 | `frontend/src-tauri/src/audio/transcription/whisper_provider.rs` |
| Parakeet provider 参考实现 | `frontend/src-tauri/src/audio/transcription/parakeet_provider.rs` |
| 音频混音 + VAD | `frontend/src-tauri/src/audio/pipeline.rs` |
| 摘要编排 | `frontend/src-tauri/src/summary/service.rs` |
| 摘要提示词/模板 | `frontend/src-tauri/src/summary/processor.rs`、`templates/*.json` |
| 本地 LLM sidecar 范例 | `llama-helper/`、`summary/summary_engine/sidecar.rs` |
| 打包配置 | `frontend/src-tauri/tauri.conf.json` |
| 默认模型常量 | `frontend/src-tauri/src/config.rs` |
| 前端引擎选择 UI | `frontend/src/components/TranscriptSettings.tsx` |
| 许可证 | `LICENSE.md` |

---

*文档基于 meetily v0.4.1 源码阅读整理。参考仓库：<https://github.com/Zackriya-Solutions/meetily>。*
