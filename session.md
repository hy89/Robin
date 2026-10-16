# 知更鸟 / Robin — 会话交接

> **给在本仓库根目录下新开的会话读的。**
> 先读这一份，就能知道做到哪了、还剩什么、有哪些坑不能再踩。
> 最后更新：2026-10-16（第三轮：Rust 测试补跑 **110/110 通过**、安装包重打为 `Robin*`、补上 FunASR CUDA 架构限制的官方出处）
>
> 本文件**不写本机绝对路径** —— 仓库会被拷到别的机器上开发。
> 凡是外部依赖，一律给获取方式（仓库地址 / 下载页），不给本地位置。

---

## 0. 这个项目是什么

**知更鸟 / Robin** —— 本地会议记录与摘要的桌面应用。录音（麦克风 + 系统声音）→ 本地 ASR 转写 → 调大模型出会议纪要。中文优先界面，数据全在本机。

技术栈：**Tauri 2.12 + Vite 8 + React 19 + TS + Tailwind v4**，后端 Rust（edition 2024）。

ASR 用 **FunASR / SenseVoiceSmall 的 llama.cpp + GGUF 版**，随包分发，运行期不需要 Python。

---

## 1. 相关仓库与外部依赖

| 用途 | 怎么拿 |
|---|---|
| **开发日志 / 决策记录** | 本仓库 `docs/development-log.md` —— **每个里程碑的关键决策、实测数据、踩过的坑都在里面**。要理解"为什么这么设计"去读它 |
| **待办** | 本仓库 `docs/TODO.md` —— 还没做、但已经想清楚要做什么的事（含验收标准）。接手前先看它 |
| **meetily**（UI / 打包 / 架构 / macOS 参考） | <https://github.com/Zackriya-Solutions/meetily> —— 需要时 clone 一份，**不用拷来拷去** |
| **FunASR 运行时可执行文件** | <https://github.com/modelscope/FunASR/releases>，标签 `runtime-llamacpp-v0.2.6` |
| **GGUF 模型** | <https://huggingface.co/FunAudioLLM/SenseVoiceSmall-GGUF>、<https://huggingface.co/FunAudioLLM/fsmn-vad-GGUF> |
| **ASR 引擎与模型（本地）** | 放在本仓库的 `vendor/`（不入库，约 800 MB），见 §5.2 |

> 参考 meetily 时**直接去它的仓库看**，本仓库不含它的副本。
> 项目**不依赖任何仓库外的目录**：代码全在 `src/` `src-tauri/` `scripts/`，大文件在 `vendor/`。

---

## 2. 当前进度（截至 2026-10-14）

| 里程碑 | 状态 |
|---|---|
| M1 骨架 + 打包跑通 | ✅ |
| M2-1 录音（麦克风） | ✅ |
| M2-2 系统声音（WASAPI loopback）+ 离线混音 | ✅ |
| M2-3 系统声音默认打开 | ✅ |
| M3 会议历史（SQLite 索引 + 侧栏 + 详情页） | ✅ |
| M4 会议纪要（大模型接线 + 进度） | ✅ |
| M6 导出（**Markdown**） | ✅ |
| 体验修复（7 条用户反馈） | ✅ |
| 🔴 事故修复：`no such column: imported` | ✅ |
| 设置页：去掉 exe/模型路径展示 | ✅ |
| 设置页：可自定义的会议纪要提示词 | ✅ |
| **M5 macOS 支持** | ⛔ **未做**（见 §6） |
| **CUDA 变体打包** | ✅ 已出安装包 `Robin (CUDA)_0.1.0_x64-setup.exe`（615 MiB，含 cuBLAS DLL + NVIDIA 许可，见 §7） |
| **通用版（CPU + Vulkan 自动）** | ✅ 已出安装包 `Robin (Universal)_0.1.0_x64-setup.exe`（244 MiB，见 §7） |
| **路径全 ASCII** | ✅ 安装包 `productName` 改成 `Robin`（安装目录不再含中文）；会议目录默认落在**安装目录下的 `Meetings`** |
| **耗时 + 实际后端可追溯** | ✅ `metadata.json` 记 `transcribe_secs` / `summary_secs` / `asr_backend` / `asr_device`；详情页与导出都显示 |
| **生成中的明显样式** | ✅ 详情页转写/纪要改成盖住内容区的遮罩（大 spinner + 进度条），不再是 tab 后面一行小字 |
| **后端文案消歧 + CUDA 实测** | ✅ 下拉框改成「自动（优先独显，其次核显，最后 CPU）」；实测 CUDA 版在 GTX 1060 上**不可用**（见 §7.2） |

**当前质量基线**（2026-10-16 在装有 Rust 1.99 + MSVC 的机器上**实测**）：

- `cargo test --lib` → **112 passed / 0 failed**（0.4s）
- `cargo check --all-targets` → **0 warning / 0 error** ✅
- `npx tsc --noEmit` → 无错 ✅
- `npm run build` → 通过（JS 282.4 KB / CSS 25.2 KB）✅
- 引擎真机实测（CPU 106.1s / Vulkan 21.1s / CUDA 失败）✅
- ⚠️ **GUI 手动走一遍没做**（录音 → 转写 → 生成中遮罩 → 耗时显示）：代码层过了测试与 tsc，但没人实际点过

**ASR 引擎按变体随包分发**：cpu 版带 CPU 构建（约 1.5 MB）、vulkan 版带 Vulkan 构建（约 50 MB）、
cuda 版带 CUDA 构建 + cuBLAS DLL、通用版带 CPU + Vulkan 两个构建。运行期 `auto` 自动挑可用的（见 §7.1）。

---

## 3. 还没做的

1. **M5：macOS 支持**（打包 + 系统音频方案 + 图标/品牌）—— 见 §6，这是最大的一块。
2. **CUDA 变体**：打包链路已补齐、安装包已产出，但**架构只覆盖 RTX 30 / 40 系** ——
   GTX 10/16 系与 RTX 20 系装上去会退回 CPU（实测，见 §7.2）。要给这些卡做 CUDA 包得自己按 `sm_61` 重建。
3. **通用版安装包**：已产出，本机端到端验证过（`auto` → Vulkan，走 GTX 1060，比 CPU 快 5 倍）。
4. **M6 的剩余部分**：PDF 导出、说话人分离 —— 当初就明确划在范围外，Markdown 导出已交付。做不做看需求。
5. **GUI 手动走一遍**（录音 → 转写 → 生成中遮罩 → 耗时显示）—— 代码层过了 110 个测试与 tsc，但没人实际点过。

---

## 4. 已知的坑（别踩第二次）

### 4.1 重编必须用 `npm run build:exe`，不能用裸 `cargo build --release`

`custom-protocol` 不是默认 feature。不带它编译时 Tauri 认为自己在 dev 模式，**不内嵌前端**，运行期去连 `http://localhost:1420` → 用户看到 `ERR_CONNECTION_REFUSED`。

```bash
npm run build:exe
```

**怎么一眼判断 exe 是好是坏**（不用启动 GUI）：

```bash
cd src-tauri
grep -qa "index-" target/release/robin.exe && echo "已内嵌前端 ✅" || echo "坏的 ❌"
```

（资源**内容**搜不到是正常的 —— Tauri 默认开 brotli 压缩。二进制里一定搜得到 `localhost:1420`，那是内嵌 config 里 `devUrl` 的字段**值**，不代表会去连。）

### 4.2 索引 schema 版本化：必须 `DROP TABLE`，且改 SCHEMA 必须 +1 版本号

**这是真出过事故的**（用户启动后会议历史直接报 `no such column: imported`）。

- `CREATE TABLE IF NOT EXISTS` 对已存在的表**什么都不做**；`DELETE FROM` **只清行、不改列**。两者组合会造出"版本号说是新结构、表其实还是旧的"的自相矛盾状态。
- 所以：**先判版本、再建表**，不符时 `DROP TABLE IF EXISTS`。
- **改了 `SCHEMA` 就必须把 `SCHEMA_VERSION` +1**，否则老库不会触发重建。当前 `SCHEMA_VERSION = 3`（v2 是被那个坏版本写坏的，v3 的唯一意义就是让坏库再重建一次）。

**设计前提**：会议**目录**才是真相，SQLite 只是**可重建的派生索引**。所以删表重建是安全的 —— 启动时 `reconcile` 会把所有会议从磁盘读回来。

### 4.3 HE-AAC（显式 SBR）的 m4s 文件

FunASR **只认 wav / mp3 / flac**。用户手上常是改过后缀的 MP4 容器（如 `.m4s` 改名 `.mp3`）。

处理在 `src-tauri/src/audio.rs`：**只按魔数判断真实容器，不看扩展名**。

- WAV / MP3 / FLAC → 原样交给 FunASR
- MP4 / M4A / M4S（ISO BMFF）→ symphonia 解成临时 WAV（`Drop` 时删）
- Ogg / 裸 AAC(ADTS) → 明确报错

**坑中坑**：symphonia 的 AAC 解码器**拒收 HE-AAC（AOT=5，显式 SBR）**，报 `aac too complex`。解法是 `aac_lc_downgrade()` —— HE-AAC 的载荷本来就是"半采样率 AAC-LC 核心 + SBR 高频重建"，把 ASC 对象类型从 5 改回核心层类型即可。只在「AOT=5 且扩展采样率正好是核心 2 倍」时才降级，否则返回 `None` 不猜。

**排查工具**：`scripts/mp4-boxes.py` / `mp4-atoms.py` / `mp4-asc.py`（列出 box / 解析 esds 里的 AudioSpecificConfig / 读 mvhd 算真实时长）。

### 4.4 错误信息要透出 anyhow 错误链

命令里统一用 `format!("{error:#}")` 而不是 `to_string()`。否则用户只能看到最外层那句话（用户之前抱怨"转写失败"看不到细节就是这个原因）。

### 4.5 这台机器上 `python -c "…"` 的 heredoc 会炸

会报 `IndentationError: unexpected indent`（shell 搅乱）。**写成 `.py` 文件再跑**，别用 `-c` 内联。

### 4.6 协作偏好

- **不要开子窗口**：设置是内联 + 可折叠的，窗口按内容自适应高度。
- **测试方式**：要测 ASR / 摘要，**直接指向一个音频文件跑**，不要"录一遍再重放"。
- 用户要**独立思考**，明确说过"不要我说什么就是什么"。有判断就直说，并给出理由。
- 文档**不要写本机绝对路径**（仓库要拷到别的机器），外部依赖给获取方式。

### 4.7 会议纪要提示词是可配置的

`AppConfig.summary_prompt`（设置页「大模型服务」里折叠的那块）。设计要点：

- **默认值 = 内置提示词**（`summary::DEFAULT_SUMMARY_PROMPT`），所以用户展开就能看到全文并改。
- **转写正文由程序追加在提示词之后**，提示词里**不要**写占位符。想加占位符功能的话要同步改 `single_pass_prompt` / `reduce_prompt`。
- **清空 = 退回内置默认**（`effective_prompt()` 兜底），避免把空提示词发给模型。
- 只影响**最终成文**那一步（`single_pass_prompt` 短文案 / `reduce_prompt` 长文案）。
  **`map_prompt` 是 map-reduce 的内部压缩环节，故意不受用户提示词影响** ——
  否则用户写的"只要三个二级标题"会被要求对每个片段执行一遍，既浪费 token 又污染要点。
- 后端命令 `summary_prompt_default` 给「恢复默认」按钮用。

**改这个功能时要同步的地方**：`summary.rs`（提示词常量 + 拼接）、`config.rs`（字段 + serde default）、
`lib.rs`（命令注册）、`types.ts` / `api.ts` / `SettingsView.tsx`。

### 4.8 `tauri --config` 合并的两个坑（打包变体必看）

- **数组是整体替换，不是追加**（RFC 7396）。所以 `tauri.universal.conf.json` 里 `externalBin`
  必须把两个引擎**都列全**，只写一个会静默丢掉另一个。
- **「匹配不到任何文件的 glob」是硬报错**（`GlobPathNotFound`）。所以给 cuda 变体用的
  `resources/cuda/*` 映射**只能放在 `tauri.cuda.conf.json`**，放基座会让 cpu/vulkan 构建直接失败。
  同理新增的 `resources/meta/*` 映射依赖 staging 先写出 `meta/asr-engines.json`。

---

## 5. 常用命令

### 5.1 构建

```bash
# 重编 exe（日常用这个）
npm run build:exe

# 四变体的安装包（会跑 staging + 打安装包，慢）
npm run build:cpu        # stage:cpu       → tauri build
npm run build:vulkan     # stage:vulkan    → tauri build --config src-tauri/tauri.vulkan.conf.json
npm run build:cuda       # stage:cuda      → tauri build --config src-tauri/tauri.cuda.conf.json
npm run build:universal  # stage:universal → tauri build --config src-tauri/tauri.universal.conf.json

# 后端测试
cd src-tauri && cargo test --lib
```

### 5.2 ⚠️ staging：ASR 可执行文件与模型从哪来

`npm run stage:cpu|vulkan|cuda|universal`（= `scripts/stage-asr.mjs`）会去 **`vendor/`**（项目内、不入库）下读：

```
vendor/runtime/funasr/llama-funasr-sensevoice*.exe   # 按变体的 engines 列表选文件名
vendor/models/funasr/sensevoice-small-q8.gguf
vendor/models/funasr/fsmn-vad.gguf
```

`vendor/` 已在 `.gitignore` 里（约 800 MB）。**换机器后这个目录是空的**，所以要么：

- 按上面的结构把文件放进 `vendor/`（推荐，代码不用改），或
- 用 `ROBIN_SRC=<路径>  npm run stage:cpu` 指向任意一个符合上述结构的目录，或
- 手动把文件放进 `src-tauri/binaries/` 和 `src-tauri/resources/models/`

**文件本身从哪下**：

- 可执行文件 → <https://github.com/modelscope/FunASR/releases>（标签 `runtime-llamacpp-v0.2.6`）
- 模型 → <https://huggingface.co/FunAudioLLM/SenseVoiceSmall-GGUF>、<https://huggingface.co/FunAudioLLM/fsmn-vad-GGUF>

变体的引擎与文件名（`scripts/stage-asr.mjs` 里的 `engines`）：

| 变体 | engines（slug → target） | 候选文件名 |
|---|---|---|
| cpu | cpu → `llama-funasr-sensevoice` | `llama-funasr-sensevoice.exe` |
| vulkan | vulkan → `llama-funasr-sensevoice` | `llama-funasr-sensevoice-gpu.exe` / `-vulkan.exe` |
| cuda | cuda → `llama-funasr-sensevoice` | `llama-funasr-sensevoice-cuda.exe` / `-gpu-cuda.exe` |
| universal | cpu → `llama-funasr-sensevoice`，vulkan → `llama-funasr-sensevoice-vulkan` | 上面 cpu 与 vulkan 两组都要有 |

`engines` 里任一引擎找不到源文件就**整体报错退出**（不产出名不副实的包）。脚本同时写出
`resources/meta/asr-engines.json`（`{"engines":["cpu","vulkan"]}`），设置页的「本包内置」读它
—— 主引擎的文件名不带后端后缀，运行时光看文件认不出它是 CPU 还是 CUDA 构建。

### 5.3 无头探针（别开 GUI 点，用这些）

```bash
cd src-tauri
cargo run --example record_probe  -- [--system] [--expect-tone]   # 真开设备录一段，校验 WAV 规格/时长/混音
cargo run --example history_probe -- <存储目录> [db路径] [关键词]  # 扫描→建索引→搜索
cargo run --example decode_probe  -- <音频文件> [out.wav]          # 打印识别到的容器 + 解码结果/错误
cargo run --example asr_probe     -- <资源目录> <音频文件> [后端]   # 打印实际选中的后端 + 设备名 + 耗时
```

`history_probe` 传 db 路径时可以指向一个**副本**，用来安全地验证 schema 迁移。
`asr_probe` 的资源目录指 `target/release`（或 `target/debug`）即可 —— 那里已经有 staging 拷进去的
`models/` 与引擎 exe；通用包跑 `auto` 期望输出 `实际使用：Vulkan`。

---

## 6. 下一站：macOS 移植（M5）—— meetily 是主要参考

### 结论先行

**不是"只替换模型、打包即可"。** 模型和 ASR 二进制是小事，**系统声音采集要重写**，这才是主要工作量。

### 6.1 ASR 引擎：有 macOS 版，但只有 Apple Silicon

`modelscope/FunASR` 的 `runtime-llamacpp-v0.2.6` 发布了：

- `funasr-llamacpp-macos-arm64.tar.gz`（约 7 MB）✅
- **没有 Intel Mac（x86_64）版本** —— 只有 linux-x64 / linux-arm64 / macos-arm64 / windows-x64

### 6.2 要改什么（按工作量排序）

| # | 改动 | 说明 |
|---|---|---|
| 1 | **系统声音采集重写** | 现在靠 WASAPI loopback（cpal 里"输出设备 + `build_input_stream`"）。macOS 上 cpal **没有** loopback，必须改用 CoreAudio process tap。**参考 meetily，见 §6.4** |
| 2 | `src/config.rs` 里 `.exe` 硬编码 | `root.join("llama-funasr-sensevoice.exe")` → 要按平台拼后缀（macOS 无后缀） |
| 3 | 麦克风 / 音频采集权限 | Info.plist 必须声明 usage description，否则一录音直接崩 |
| 4 | `src-tauri/tauri.conf.json` | `targets: ["nsis"]` → macOS 要 `["app", "dmg"]`；`icon.icns` 已经有了 |
| 5 | 签名 / 公证 | 要分发给他人需 Apple Developer 账号 codesign + notarize，否则 Gatekeeper 拦 |
| 6 | 打包资源 | `externalBin` 放 macos-arm64 的二进制。stage 脚本的 `hostTriple()` 已能自动识别 triple 与后缀，**不用改** |

### 6.3 已经天然跨平台、不用改的

- `src/asr.rs` 的 `hide_console_window()` 已有 `#[cfg(not(target_os = "windows"))]` 空实现
- `src/main.rs` 的 `windows_subsystem` 是 `cfg_attr` 条件编译
- `symphonia` / `hound` / `rusqlite(bundled)` / `cpal` 本身都跨平台

### 6.4 meetily 的 macOS 实现（**核心参考**）

**先 clone meetily**（<https://github.com/Zackriya-Solutions/meetily>），然后看这些文件：

| 路径（相对 meetily 仓库根） | 看什么 |
|---|---|
| `frontend/src-tauri/src/audio/capture/core_audio.rs` | ⭐ **核心**。macOS 系统声音怎么采 |
| `frontend/src-tauri/src/audio/capture/backend_config.rs` | 各平台的采集后端怎么分支 |
| `frontend/src-tauri/src/audio/devices/platform/macos.rs` | macOS 设备枚举 |
| `frontend/src-tauri/src/audio/permissions.rs` | 权限检查 / 引导用户去系统设置 |
| `frontend/src-tauri/Info.plist` | 三个 usage description（见下） |
| `frontend/src-tauri/entitlements.plist` | 四个 entitlement（见下） |
| `frontend/src-tauri/tauri.conf.json` | `bundle.macOS` 段怎么配 |
| `frontend/src-tauri/src/audio/pipeline.rs` | 采集→混音→落盘流水线（我们自己的在 `src/recorder.rs` + `src/mix.rs`） |

**关键机制（读 core_audio.rs 的收获）**：

- macOS 14.4+ 用 **CoreAudio process tap + aggregate device**：
  `ca::TapDesc::with_mono_global_tap_excluding_processes(...)` → `create_process_tap()` → 建 aggregate device 承载它。
- ⚠️ **aggregate device 里只放 tap，不要放输出设备** —— 否则 tap 和输出设备会各出一份音频，变成回声。
- 权限走 `NSAudioCaptureUsageDescription`（macOS 14.4+）。**权限被拒时 tap 返回的是全零静音，不是报错** —— 这个静默失败很坑，要主动检测。
- 依赖：`cidre = { git = "https://github.com/yury/cidre", rev = "a9587fa", features = ["av"] }`（还有 `ringbuf`、`futures-util`、`objc`、`core-graphics`）。

**Info.plist 需要**：`NSMicrophoneUsageDescription`、`NSAudioCaptureUsageDescription`、`NSScreenCaptureUsageDescription`。

**entitlements.plist 需要**：`com.apple.security.device.audio-input`、`audio-output`、`microphone`、`screen-capture`（都设 true）。

**tauri.conf.json 的 `bundle.macOS`**：`entitlements`、`signingIdentity`、`hardenedRuntime: true`。

### 6.5 验证限制

在 Windows 上 `cargo check --target aarch64-apple-darwin` **走不到头**：会停在 `cc-rs`（缺 macOS 的 C 工具链，`rusqlite/bundled` 要编 SQLite amalgamation）。**这是环境限制，不是代码问题。** 真正的编译和运行必须在 macOS 上做 —— 这正是 M5 一直被标为阻塞的原因。

---

## 7. 打包变体：CUDA 与通用版

### 现状

`vendor/runtime/funasr/` 里三个引擎构建都在（CPU / Vulkan / CUDA + cuBLAS DLL）；
打进哪个由 `npm run stage:<变体>` 决定，四个变体的链路都已跑通并出过安装包。

### 下载

<https://github.com/modelscope/FunASR/releases>，标签 `runtime-llamacpp-v0.2.6`：

| 资产 | 大小 | 适用 |
|---|---|---|
| `funasr-llamacpp-windows-x64-cuda.zip` | 393 MB | CUDA arch **86**（`sm_86`）—— 只覆盖 **RTX 30 系 / 40 系**（8.6 / 8.9）。⚠️ 旧文档写的「GTX 10 系 ~ RTX 40 系绝大多数 N 卡」是**错的**，见 §7.2 |
| `funasr-llamacpp-windows-x64-cuda-blackwell.zip` | 394 MB | arch **120**（`sm_120`）—— **仅 RTX 50 系** |

#### 「FunASR 不支持 GTX 1060」的官方出处

发布页原话（<https://github.com/modelscope/FunASR/releases/tag/runtime-llamacpp-v0.2.6>）：

> `windows-x64-cuda` targets CUDA architecture **86**.
> `windows-x64-cuda-blackwell` targets CUDA architecture **120** (`sm_120`) for RTX 50 / Blackwell GPUs.
> … **Build from source for other GPU architectures.**

也就是说官方**只发布 arch 86 / arch 120 两个 CUDA 构建**，其他架构要自己编 —— 1060 不在其中。
配上 NVIDIA 的两条事实即可判定：

| 依据 | 出处 |
|---|---|
| GTX 1060 = **计算能力 6.1**（Pascal）；RTX 3060 = 8.6、RTX 4090 = 8.9 | <https://en.wikipedia.org/wiki/CUDA>（CC 表）、<https://developer.nvidia.com/cuda-gpus> |
| cubin **只在同一主版本内**向前兼容：*"binary compatibility is guaranteed from one minor revision to the next one, but not from one minor revision to the previous one or **across major revisions**"* | <https://docs.nvidia.com/cuda/archive/12.2.0/cuda-c-programming-guide/index.html>（Binary Compatibility 一节） |

6.1 与 8.6 跨了主版本 → `sm_86` 的 cubin 装不上 1060，且该构建**不含 PTX**（无 JIT 兜底）。

### 7.2 ⚠️ CUDA 版的架构限制（2026-10-15 实测，GTX 1060）

**结论：官方 CUDA 构建在 GTX 1060 上跑不起来，Vulkan 才是这块卡的正确答案。**

```
$ llama-funasr-sensevoice-cuda.exe ... --backend cuda
ggml_cuda_init: failed to initialize CUDA: (null)
CUDA backend requested, but no GPU backend is available; build with -DGGML_CUDA=ON
```

原因（已核实）：

```bash
grep -a -o "sm_[0-9]\{2,3\}" llama-funasr-sensevoice-cuda.exe | sort -u
# → sm_86          （只有这一种，且没有 PTX，不存在 JIT 兼容）
```

GTX 1060 是 **Pascal = 计算能力 6.1**。CUDA 的机器码只在**同一主版本内向前兼容**
（`sm_86` 的 cubin 能跑 8.6 / 8.7 / 8.9），跨主版本不行，所以 6.1 装不上。

| 显卡 | 计算能力 | CUDA 版 |
|---|---|---|
| RTX 30 系 / RTX 40 系 | 8.6 / 8.9 | ✅ |
| **GTX 10 系（含 GTX 1060）** | **6.1** | ❌ 退回 CPU |
| GTX 16 系 / RTX 20 系 | 7.5 | ❌ 退回 CPU |
| RTX 50 系 | 12.0 | ❌ 要用 blackwell 构建 |

**同一台机器、同一段 3 分钟音频的实测**（`testdata/27695973327-1-30216.mp3` 前 3 分钟转成 16k wav）：

| 后端 | 耗时 | 备注 |
|---|---|---|
| CPU（`llama-funasr-sensevoice.exe`） | **106.1 秒** | 约 1.7× 实时 |
| **Vulkan（`-gpu.exe`，走 GTX 1060）** | **21.1 秒** | 约 8.5× 实时，**快 5 倍** |

Vulkan 的 stderr 会打印它到底选了哪块卡，这正是 `asr_device` 的数据来源：

```
ggml_vulkan: 0 = NVIDIA GeForce GTX 1060 (NVIDIA) | uma: 0 | ...
ggml_vulkan: 1 = Intel(R) UHD Graphics 630 (Intel Corporation) | uma: 1 | ...
initializing vulkan backend on Vulkan0 (NVIDIA GeForce GTX 1060)
```

> 下面这组数据测自一台**装有 GTX 1060 的机器**。**当前这台开发机只有 Intel 核显**
> （Vulkan 只枚举出 `Intel(R) Graphics`，也没有 `nvidia-smi`），复现不了这组数字。
> 想要 GTX 10/16 系、RTX 20 系的 CUDA 包，得自己
> `cmake -DGGML_CUDA=ON -DCMAKE_CUDA_ARCHITECTURES=61` 重新构建；
> 本机没有 MSVC（`cl.exe`），**编不了 CUDA**，所以这条路暂时走不通。

### 7.3 对外只发两个包

| 包 | 命令 | 给谁 |
|---|---|---|
| **通用版** | `npm run build:universal` | 默认推荐。内置 CPU + Vulkan，覆盖核显与绝大多数独显（含 GTX 1060） |
| **CUDA 版** | `npm run build:cuda` | 明确知道对方是 RTX 30 / 40 系 |

`cpu` / `vulkan` 单变体包保留用于排查，不再对外发。

### 7.4 安装路径必须全 ASCII

`productName` 是 **ASCII** 的：`Robin` / `Robin (Vulkan)` / `Robin (CUDA)` / `Robin (Universal)`。

NSIS 的默认安装目录是 `<base>\${productName}`（模板里 `StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"`），
所以中文 productName 会装到 `...\知更鸟\`。**中文路径传给 FunASR 子进程会按 ANSI 解码成乱码，
模型直接加载不上** —— 这是本次改名的唯一原因。

Tauri 的 NSIS 配置里**没有** `installDir` 字段（可选项只有 `template` / `installerHooks` / `installMode` …），
想「保留中文 productName 只把目录改 ASCII」就必须自带一份 `installer.nsi` 模板，
维护成本不值 —— 所以直接让 `productName` 用英文名。**窗口标题仍是「知更鸟」**
（`app.windows[].title`，与 `productName` 无关）。

### ✅ DLL 缺口已修，安装包已产出（2026-10-15）

CUDA 包除了 exe 还带 **`cublas64_13.dll` 和 `cublasLt64_13.dll`，必须和 exe 放同一目录**，否则目标机上启动即失败。

现在的做法：

- `scripts/stage-asr.mjs` 对 cuda 变体会把 `vendor/runtime/funasr/` 下所有 `cublas*.dll` 拷到 `src-tauri/resources/cuda/`，
  并带上 `NVIDIA-CUDA-LICENSE.txt`（许可缺失只警告、不拦构建）；**一个 DLL 都没找到就报错退出**（避免悄悄产出缺 DLL 的包）。
  切到 cpu/vulkan 时清掉该目录。
- `src-tauri/tauri.cuda.conf.json` 用 `bundle.resources` 把 `resources/cuda/*` 映射到资源根目录 ——
  Windows 上资源根目录就是 exe 所在目录，DLL 与许可因此和 sidecar exe 同目录。
  （`--config` 走 RFC 7396 递归合并，不会覆盖基座里的 `externalBin` / 模型映射。）

**已落地的实物**：`funasr-llamacpp-windows-x64-cuda.zip`（sha256 校验通过）解压出的 exe 改名成
`llama-funasr-sensevoice-cuda.exe`，和两个 DLL + 许可一起放进 `vendor/runtime/funasr/`；
`npm run build:cuda` 产出 `Robin (CUDA)_0.1.0_x64-setup.exe`（615 MiB）。
`target/release/` 里 DLL 与许可确实落在 `robin.exe` 同一层。

⚠️ **CUDA 推理没在真机上验证过**：官方 CUDA 构建只含 `sm_86`，在 GTX 1060（Pascal，sm_61）上实测报
`no GPU backend is available` —— 这是**架构不匹配**；当前这台开发机则只有 Intel 核显，连 N 卡都没有（见 §7.2）。

### 通用版：CPU + Vulkan 自动（2026-10-15）

给「不知道对方什么显卡」的场景：一个包内置 **CPU + Vulkan 两个引擎**，运行期自动挑。

- 身份独立：`productName = 知更鸟 (通用版)`、`identifier = com.robin.desktop.universal`
  （→ 独立配置目录，装它要重填 API Key；把存储目录指回原来的 `Meetings` 即可重新索引历史）。
- 命名约定：**主引擎在所有变体里都叫 `llama-funasr-sensevoice.exe`**（这样 `config.asr_executable`
  的默认值与路径自愈都不用改）；附加引擎叫 `llama-funasr-sensevoice-<slug>.exe`。
  通用版 = 主引擎（CPU）+ `llama-funasr-sensevoice-vulkan.exe`。
- `auto` 的候选顺序（`asr.rs::engine_candidates`，纯函数、可单测）：
  `-vulkan.exe` → `-cuda.exe` → 主引擎（依次试 vulkan/cuda/cpu 参数）。
  命中的 `(Backend, PathBuf)` 缓存在进程内，只探测一次。
- 设置页多一行「本包内置：CPU、Vulkan」（多于一个引擎时才显示），数据来自
  `resources/meta/asr-engines.json`。

**实测各构建支持的后端**（本机 Intel 核显，Vulkan 驱动可用）：

| 构建 | `--backend cpu` | `--backend vulkan` | `--backend cuda` |
|---|---|---|---|
| CPU 版 | ✅ | ❌ | ❌ |
| Vulkan 版 | ✅ | ✅（Intel(R) Graphics） | ❌ |
| CUDA 版 | ✅ | ❌ | ✅（需 N 卡） |

两点结论：**CPU 后端每个构建都自带**（ggml 内置），所以 cuda 版在没 N 卡的机器上会退回 CPU 而不是失败；
Vulkan / CUDA 是可选后端，只有对应构建里才有。后端不匹配时运行时在**加载模型之前**就报错退出，
所以 `auto` 挨个试的代价很小。

**产物与验证**：

- `npm run build:universal` → `Robin (Universal)_0.1.0_x64-setup.exe`（**244 MiB**）。
  `target/release/` 里两个引擎 exe 与 `meta/asr-engines.json` 都在 `robin.exe` 同一层。
- `cargo run --example asr_probe -- target/release 某个.wav auto` → **实际使用：Vulkan**（走 `-vulkan` 兄弟文件）。
- 把 cuda exe 单独放进一个资源目录（无 N 卡）跑同一条命令 → **实际使用：CPU**（两次 GPU 失败被跳过）。

### 想先单独验证 exe（零改动）

把 zip 解压到 CUDA 机器，模型拷过去，直接跑：

```
llama-funasr-sensevoice.exe -m sensevoice-small-q8.gguf --vad fsmn-vad.gguf -a 某个.wav --backend cuda
```

先确认 `--backend cuda` 真能用、速度提升多少，再决定值不值得为它做打包。

---

## 8. 架构速览

### 后端（`src-tauri/src/`）

| 文件 | 职责 |
|---|---|
| `lib.rs` | Tauri 命令 + 事件接线（所有 `#[tauri::command]`） |
| `asr.rs` | 调 FunASR exe 转写；**多引擎候选解析**（auto/cpu/vulkan/cuda）；解析输出；**从 stderr 认实际用的显卡**（`parse_device`）；返回 `RunInfo`（后端 / 设备 / 耗时） |
| `audio.rs` | **容器魔数识别 + MP4/M4A 解码成 WAV**（含 HE-AAC 降级） |
| `recorder.rs` | 麦克风 + 系统声音采集，增量落 WAV |
| `mix.rs` | 离线混音（低通 + 重采样 + 软限幅） |
| `history.rs` | 会议目录清单 + SQLite 索引 + reconcile + 导出；清单里记耗时与实际后端 |
| `session.rs` | 会议目录创建 / 命名 |
| `config.rs` | 单个 JSON 配置 + 资源路径注入；默认会议目录 = `exe_dir()/Meetings` |
| `summary.rs` | 大模型纪要（map-reduce + 进度 + **用户可自定义的提示词**） |

### 前端（`src/`）

| 文件 | 职责 |
|---|---|
| `App.tsx` | 三种视图：`record` / `settings` / `meeting` |
| `lib/session.tsx` | **长任务提升到 App 级**（切页不中断转写/纪要） |
| `lib/api.ts` / `lib/types.ts` | 命令封装 / 类型 |
| `lib/asr.ts` | **后端文案的唯一出处**：下拉选项、`CUDA_CAVEAT`（架构限制）、`cudaFallbackHint()`（本包含 CUDA 却跑了 CPU 时点名解释）、`describeBackend()`、`totalSecs()` |
| `lib/format.ts` | 时长 / 秒数格式化（含 `formatSeconds()`，与后端 `format_secs` 对齐） |
| `components/Sidebar.tsx` | 会议列表 + 搜索 + 任务状态条 |
| `components/RecordView.tsx` | 录音 UI（电平条 / 计时 / 暂停继续 / 停止） |
| `components/MeetingDetailView.tsx` | 会议详情：转写 tab + 纪要 tab、改名、导出、删除 |
| `components/SettingsView.tsx` | 设置（大模型 / 语音识别 / 录音设备） |

### 数据模型（**重要设计前提**）

**会议目录才是真相，SQLite 只是可重建的派生索引。**

每个会议是一个目录，里面有：

- `metadata.json` —— 清单（标题、时间、时长、音频文件名、来源路径，以及
  `transcribe_secs` / `summary_secs` / `asr_backend` / `asr_device` 四项运行信息）
- `transcript.md` —— 转写
- `summary.md` —— 纪要（可选）
- 音频文件

用户会在资源管理器里搬动 / 删除目录，也会改 `storage_dir`，所以索引必须能从磁盘重建。**任何"索引和磁盘不一致"的情况，一律以磁盘为准。**

会议目录结构、命令表、字段含义的完整说明在 `docs/development-log.md` 里。

---

## 9. 给新会话的建议开场

> 我在这个仓库（知更鸟 / Robin）开发。先读 `session.md`，再读 `docs/development-log.md`。
> 我要做的是 <M5 macOS / CUDA / 别的>。
>
> 想快速知道「上次改了什么、还剩什么」，直接看
> **`docs/2026-10-15-改动清单与待办.md`** —— 那一份是按需求逐条列的改动 + 待办。

**动手前先跑一遍基线**，确认起点是干净的：

```bash
cd src-tauri && cargo test --lib
cd .. && npx tsc --noEmit
```
