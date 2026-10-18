# 知更鸟 / Robin — 会话交接

> **给在本仓库根目录下新开的会话读的。**
> 先读这一份，就能知道做到哪了、还剩什么、有哪些坑不能再踩。
> 最后更新：2026-10-17（第四轮：**修导入模式不自动生成纪要**、**运行日志落盘 + 失败弹窗**、
> 通用版 `productName` 去掉 `(Universal)` 后缀、纪要请求加固；
> 第五轮：**手动生成纪要后侧栏不刷新**、**纪要错误归类 + 打开日志文件**、
> **转写/纪要可中断**、**区分「未转写」与「未识别到人声」**）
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
| **功能与用法（用户向）** | 本仓库 `README.md` —— v0.1.0 基线：支持什么功能、什么设备、怎么用 |
| **构建与打包（开发向）** | 本仓库 `docs/开发与打包.md` —— 怎么跑起来、怎么打包、踩过哪些坑、目录结构 |
| **开发日志 / 决策记录** | 本仓库 `docs/development-log.md` —— **每个里程碑的关键决策、实测数据、踩过的坑都在里面**。要理解"为什么这么设计"去读它 |
| **待办** | 本仓库 `docs/TODO.md` —— 还没做、但已经想清楚要做什么的事（含验收标准）。接手前先看它 |
| **版本记录** | 本仓库 `docs/CHANGELOG.md` —— 每个版本能做什么、修了什么 |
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
| **导入模式自动纪要** | ✅ 修掉（导入流程压根没调 `generateSummary`，见 §4.9） |
| **运行日志 + 失败弹窗** | ✅ `logs/robin-YYYY-MM-DD.log`，按天轮转保留 7 天；纪要失败弹窗（见 §4.11、`docs/TODO.md` 第 1 条） |
| **纪要请求加固** | ✅ 空正文报错、补 `max_tokens`、加超时、兼容数组形态（见 §4.10） |
| **通用版命名** | ✅ `productName` 从 `Robin (Universal)` 改成 `Robin`；CUDA / Vulkan 仍带后缀 |
| **手动纪要刷新侧栏** | ✅ 详情页生成纪要 / 重新转写成功后调 `refreshHistory()`（见 §4.12） |
| **错误提示精简 + 打开日志文件** | ✅ 后端归类成一句人话；`open_log_file` 直接打开当前日志文件（见 §4.13） |
| **转写 / 纪要可中断** | ✅ `cancel.rs`：ASR 按 PID 杀进程、纪要丢 future；`JobPhase = "cancelled"`（见 §4.14） |
| **未转写 vs 未识别** | ✅ 索引加 `transcribed`，`SCHEMA_VERSION` 3 → 4（见 §4.15） |
| **导出 DOCX** | ✅ `export.rs`：按目标路径扩展名分流，Markdown 与 Word 内容逐节对应（见 §4.19） |
| **输出上限可配** | ✅ 分段提取原来写死 1024 → 做成 `summary_max_tokens`（默认 8192）；单段失败不再拖垮整份（见 §4.20） |

**当前质量基线**（2026-10-17 在装有 Rust 1.99 + MSVC 的机器上**实测**）：

- `cargo test --lib` → **151 passed / 0 failed**（0.7s）
- `cargo check --all-targets` → **0 warning / 0 error** ✅
- `npx tsc --noEmit` → 无错 ✅
- `npm run build` → 通过（JS 291.5 KB / CSS 26.3 KB）✅
- 引擎真机实测（CPU 106.1s / Vulkan 21.1s / CUDA 失败）✅
- ⚠️ **GUI 手动走一遍没做**（录音 → 转写 → 生成中遮罩 → 耗时显示）：代码层过了测试与 tsc，但没人实际点过

**ASR 引擎按变体随包分发**：cpu 版带 CPU 构建（约 1.5 MB）、vulkan 版带 Vulkan 构建（约 50 MB）、
cuda 版带 CUDA 构建 + cuBLAS DLL、通用版带 CPU + Vulkan 两个构建。运行期 `auto` 自动挑可用的（见 §7.1）。

---

## 3. 还没做的

1. **M5：macOS 支持**（打包 + 系统音频方案 + 图标/品牌）—— 见 §6，这是最大的一块。
2. **CUDA 变体**：打包链路已补齐、安装包已产出，但**架构只覆盖 RTX 30 / 40 系** ——
   GTX 10/16 系与 RTX 20 系装上去会退回 CPU（实测，见 §7.2）。要给这些卡做 CUDA 包得自己按 `sm_61` 重建。
3. **ASR 引擎插件化**：引擎目前是**编译期写死**的，换模型要改代码重打包。
   候选（Qwen3-ASR / MiMo v2.5 ASR）的对比分析还没做，见 `docs/TODO.md` 第 2 条
   —— 那条明确写了「先别动手」。
4. **说话人分离**：没做。**PDF 导出**也没做（Markdown 与 Word 已有）。

已经交付、别再当成待办的：通用版安装包、GUI 端到端验证（用户实机跑过很多轮：
录音 / 导入 / 中断 / 导出都点过）、Markdown 与 Word 导出。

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

### 4.9 转写之后的收尾必须只有一份实现

**真出过 bug**：`session.tsx` 里录音（`runTranscription`）和导入（`importAudio`）是两条独立流程，
导入那条**压根没调 `generateSummary`**，还硬编码了 `setSummaryPlanned(false)` ——
于是「自动生成纪要」在导入模式下静默失效（没纪要、没标签、流程条少一格），
而录音模式一切正常，很难联想到是两条流程走了不同的代码。

现在抽出了 `runSummaryStep()` + `summaryIsPlanned()`，两条路径共用。
**以后再加「转写后要做什么」的事，只改这一处。**

### 4.10 纪要请求的四个静默失败点（都修了，改这块时别退回去）

1. `content` 是空字符串时 `.as_str()` 返回 `Some("")` → 会被当成「生成成功」，
   写下一个空的 `summary.md`。**空正文必须报错，且不能落盘。**
2. OpenAI 兼容分支**没传 `max_tokens`**（Anthropic 传了）→ 服务端可能用很小的默认值，
   纪要悄悄被截断或返回空正文，而响应依旧是 200。**两个分支都要传。**
3. `reqwest::Client::new()` **没有任何超时** → 服务端挂住时界面永远转圈，
   既没结果也没错误。现在建连 20s / 总 300s。
4. `content` 只认字符串 → Anthropic（一直是数组）和部分 OpenAI 兼容实现拿不到内容。
   `extract_text()` 现在字符串与 `[{type,text}]` 数组都支持。

### 4.11 日志与「失败要看得见」

- 所有排查信息落盘到 `<安装目录>\logs\robin-YYYY-MM-DD.log`（`logging.rs`），
  打包后 GUI 的 stderr 没人看得到，**不写日志等于没有日志**。
- **API Key 一律过 `logging::redact()`** 再写，别图省事直接 `format!`。
- 纪要失败会**弹窗**（`NoticeDialog`），不是页面上那行容易被错过的黄字。
- 列表与详情对 `has_summary` 的口径必须一致（存在**且非空**），
  否则会亮出一个点进去什么都没有的「纪要」标签。

### 4.12 侧栏列表只在 `historyVersion` 变化时才重拉

`Sidebar` 的 `MeetingList` 不轮询、不订阅事件，只在 `historyVersion` 或搜索词变化时
重新 `listMeetings()`。所以**任何改变会议状态的写操作**（生成纪要、重新转写、改名、删除）
都必须调一次 `session.refreshHistory()`，否则界面要等重启才更新。

已经踩过：详情页点「生成纪要」后纪要写进磁盘了，侧栏却没有「纪要」标签。

### 4.13 错误提示只给人话，详情进日志

用户明确要求：*「不要把所有内容都打印到桌面端」*。

- `summary.rs` 里 `status_hint()` / `transport_hint()` 把失败归类成一句可执行的话；
  **原始 URL、状态码、响应体只写日志**。
- 弹窗按钮是 `open_log_file`（**当前日志文件**），不是 `reveal_log_folder`。
  设置页里那个「打开日志文件夹」保留 —— 那是浏览历史日志的入口。

> ⚠️ **状态码不一定是模型服务给的**。地址填错时请求会打到 CDN / WAF / 网关 / 普通网站，
> 它们照样回 401 / 403 / 404 / 405。所以 `status_hint(status, api_like)` 的第二个参数
> 由 `looks_like_api_error(响应体)` 算出来：只有响应体像模型接口的错误
> （`{"error": …}` / `{"type":"error",…}`）才敢说「Key 没权限」；
> 不像就一律指向**接口地址**。**别只按状态码下结论。**
>
> 实测样本（2026-10-17）：
> - `POST https://example.com/chat/completions` → `405` + `text/html` → 地址问题
> - `POST https://api.openai.com/v2/chat/completions` → `404` + 空体 → 地址问题
> - `POST https://api.openai.com/v1/chat/completions`（假 Key）→ `401` + `text/plain`
>   但体是 `{"error":{…}}` → **认证问题**（所以不能靠 content-type 判断，要看响应体）

### 4.14 取消：ASR 必须杀进程，纪要丢 future 就行

- `Command::output()` 会一直等到子进程退出，**丢掉 async future 是停不掉一个正在推理的 exe 的**。
  所以 ASR 改成 `spawn()` + `wait_with_output()`，登记 PID，取消时 `taskkill /F /PID`
  （带 `CREATE_NO_WINDOW`，否则 GUI 进程会闪一个黑框）。
- 纪要纯 async，`tokio::select!` 丢掉 future 即可，在途 HTTP 与 map-reduce 并发任务一起取消。
- **取消 ≠ 失败**：`JobPhase` 有独立的 `"cancelled"`，界面用琥珀色说「已中断」。
  取消时**不写** `transcript.md` / `summary.md`，已有内容不会被覆盖。
- ⚠️ `cancel` 模块的测试必须串行（`SERIAL` 锁）：取消状态是进程级全局的，
  `cargo test` 默认并行会把彼此的 `begin()` / `request()` 踩掉，表现为「取消了却还在等」。

### 4.15 「未转写」≠「未识别」

- `transcribed`（转写**是否执行过**）和 `has_transcript`（正文是否非空）是两个字段。
- 判据 `was_transcribed()` = `manifest.transcribe_secs.is_some() || 正文非空`。
  后半段是给 2026-10-15 之前的老会议兜底 —— 那时清单里还没有耗时字段，
  只看 `transcribe_secs` 会让它们集体变成「未转写」。
- `SCHEMA_VERSION` 3 → 4。**以后动 SCHEMA 记得再 +1**（见 §4.2）。

### 4.16 日志要「能查」，但不能是噪音

- **ASR 的 stderr 成功时不记**。一次 258 段的转写，stderr 原始 50611 字符
  （每个 VAD 分段都打一遍 `[sensevoice] building graph …`），对排查零增量价值。
  「用了哪个引擎、哪块卡」已经由 `RunInfo` 落在「转写完成：后端=… · 设备名」那一行。
  **失败时才记**（那时它才是关键证据）。
- 但**纪要的响应要记一小段**：模型偶尔回一段莫名其妙的东西（整篇纪要三个小节全是「无」），
  只记「正文 34 字符」永远查不出原因。现在记 `finish_reason` + 正文开头 200 字符
  （`logging::snippet`）。
- 判断标准：**这条日志能不能回答一个具体的排查问题**。答不上就别记。

### 4.17 纪要「有时只出几十个字」不是我们的 bug

实测：同一场会议、同样的 `提示词=4996 字符`，14:31 回 34 字符（6.2s）、
14:32 回 1610 字符（22.2s）。输入相同输出天差地别 → 服务端不确定性。

已做三件事：

1. `temperature` **0.2 → 0**（纪要要稳定复述，不需要发挥）
2. 日志记 `finish_reason` + 正文开头，下次能直接看出模型抽了什么风
3. `looks_empty()`：转写 ≥ 1000 字符而纪要 < 80 字符 → 判定空壳，**重试一次**并记 WARN

> 重试只做一次，不做循环 —— 模型真觉得没内容可写，重试也救不回来。

### 4.18 详情页是 `<pre>`，写进去的空行会原样显示

模型经常在正文前带 `\n\n`，`<pre>` 会原样渲染成「纪要没顶格」。
`write_summary` 落盘前 `trim()`，`history::get` 读的时候也 `trim()`
（这样磁盘上的老文件不用重写也能正常显示）。

---

## 5. 常用命令

### 4.19 DOCX 导出（改这块前先读）

- 格式由**目标路径的扩展名**决定（`export::export`）—— 后端只认路径，不认前端点了哪个菜单。
  认不出的后缀一律走 Markdown（挨着源码的 IPC 调用没有「diff」依赖）。
- Word 版用 `docx-rs`，`--no-default-features`（不拉 image 特性，省几个 crate）。
- 样式用 Word 内置 style id（`Heading 1` / `Heading 2`），导航窗格才认得出层级；
  中文必须单独指定 `eastAsia` 字体，否则汉字掉回默认宋体。
- ⚠️ **每开一篇列表都要发一套独立编号**。共用一份 numbering 的话，
  「待办事项」的 1、2 和「待确认事项」的 1 会被 Word 连成 1、2、3。
  `ListStyles` 就是干这个的；验证方式：解包看 `<w:numId>` 有几组。
- 只解析纪要用得上的 markdown 形态。纪要格式由提示词固定，别做成通用渲染器。
- 元信息由 `history::export_meta()` 单点提供，两种格式共用 —— 否则会各说一套。

### 4.20 纪要的输出上限：别再写死

**踩过的坑**：分段提取原来写死 `MAP_MAX_TOKENS = 1024`。近 3 小时、五六万字的转写切 10 段，
第 6 段报「模型输出被长度上限截断，没有留下正文」。

不是上下文不够 —— Agnes 2.5 Flash 上下文 **512K**、最大输出 **65.5K**。
是 1024 太小：会「先想后说」的模型把 token 全花在推理上，正文一个字没留下，
而 `finish_reason` 仍是 `length`，于是被判成「输出被截断」。

现在的规矩：

- 输出上限是**参数** `config.summary_max_tokens`（默认 8192，下限保护 256）。
  分段提取与最终成文共用它 —— **不要再引入第二个写死的常量**。
- **单段失败不丢内容**：`extract_chunk()` 失败就把这一段**劈成两半**重试
  （6000→3000→1500→750，`MIN_SPLIT_CHARS=800` 兜底）。**不要改成「跳过」** ——
  跳过等于纪要里少一块内容而用户不知道，比报错更糟。
  真劈到最小粒度仍失败才计数，并在纪要末尾标注「有 N 处内容未能提取」。
  只有**全部**段都失败才整个报错。
- **汇总阶段也有输入上界**：要点总量超过 `REDUCE_INPUT_CHARS`（24000 字符）时，
  `condense()` 先按每 `MERGE_GROUP`（4）段一轮合并压短，再进最终成文。
- 段数**不是固定值**：`CHUNK_SIZE = 6000` 字符/段，段数 = 内容长度 ÷ 6000。
- 报错文案必须指向可调的参数（「设置 → 单次输出上限」），别让人去换模型。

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
