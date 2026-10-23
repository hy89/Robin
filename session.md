# 知更鸟 / Robin — 会话交接

> **给在本仓库根目录下新开的会话读的。**
> 先读这一份，就能知道做到哪了、还剩什么、有哪些坑不能再踩。
> 最后更新：**2026-10-22**（**转写整体换成 sherpa-onnx 进程内解码**、打包合并成
> **单一 CPU 版**（825 MB → 252 MB）、**在 GTX 1060 上把 CUDA 实测否掉**，
> 以及在 10-22 **把 Qwen3「准确」模式整体删除** —— 只剩 SenseVoice 一条路。
> CUDA 结论见 [`docs/CUDA实测记录.md`](docs/CUDA实测记录.md)，代码里已无任何 GPU 后端与引擎选择）
>
> 本文件**不写本机绝对路径** —— 仓库会被拷到别的机器上开发。
> 凡是外部依赖，一律给获取方式（仓库地址 / 下载页），不给本地位置。

---

## 0. 这个项目是什么

**知更鸟 / Robin** —— 本地会议记录与摘要的桌面应用。录音（麦克风 + 系统声音）→ 本地 ASR 转写 → 调大模型出会议纪要。中文优先界面，数据全在本机。

技术栈：**Tauri 2.12 + Vite 8 + React 19 + TS + Tailwind v4**，后端 Rust（edition 2024）。

ASR 用 **sherpa-onnx 1.13.8（进程内解码）+ SenseVoice int8 ONNX**，随包分发，运行期不需要 Python。
切分仍用 FunASR 的 `llama-funasr-vad.exe`（只出边界，1.5 MB）。
**没有第二个引擎。** Qwen3-ASR 曾作为「准确」模式接过一版，因太慢（22.7 分钟会议 6.2 分钟）
+ 模型 987 MB + 显卡更慢，2026-10-22 整体删除。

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
| **sherpa-onnx 运行库（构建期链接 + 运行期分发）** | <https://github.com/k2-fsa/sherpa-onnx/releases>，标签 **v1.13.8**，取 `sherpa-onnx-v1.13.8-win-x64-shared-MD-Release-lib.tar.bz2` 里 `lib/` 下的 `.dll` 与 `.lib` |
| **SenseVoice 模型（int8 ONNX + 词表）** | <https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17>（`model.int8.onnx` + `tokens.txt`） |
| **VAD 可执行文件** | <https://github.com/modelscope/FunASR/releases>，标签 `runtime-llamacpp-v0.2.6`，Windows **AVX2** 包里的 `llama-funasr-vad.exe` |
| **fsmn-vad 模型** | 同上（`download-funasr-model.sh vad`），或 <https://huggingface.co/FunAudioLLM/fsmn-vad-GGUF> |
| **说话人分离模型（v0.3.0）** | 分割 <https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0>（`model.int8.onnx`）；声纹 <https://huggingface.co/csukuangfj/speaker-embedding-models>（`3dspeaker_speech_eres2net_base_200k_sv_zh-cn_16k-common.onnx`，39.6 MB）。下载后按 §5.2 的名字放进 `vendor/models/diarization/` |
| **ASR 引擎与模型（本地）** | 放在本仓库的 `vendor/`（不入库，约 300 MB），见 §5.2 |

> 参考 meetily 时**直接去它的仓库看**，本仓库不含它的副本。
> 项目**不依赖任何仓库外的目录**：代码全在 `src/` `src-tauri/` `scripts/`，大文件在 `vendor/`。

---

## 2. 当前进度（截至 2026-10-21）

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
| ~~CUDA / Vulkan / 通用变体~~ | ❌ **已废弃并删除**（2026-10-21）：实测 GPU 全面更慢，代码里已无 GPU 后端，见 [`docs/CUDA实测记录.md`](docs/CUDA实测记录.md) |
| **路径全 ASCII** | ✅ 安装包 `productName` 是 `Robin`（安装目录不含中文）；会议目录默认落在**安装目录下的 `Meetings`** |
| **耗时可追溯** | ✅ `metadata.json` 记 `transcribe_secs` / `summary_secs`（以及恒为 `CPU` 的 `asr_backend`）；详情页与导出只显示耗时，不再写引擎 |
| **生成中的明显样式** | ✅ 详情页转写/纪要改成盖住内容区的遮罩（大 spinner + 进度条），不再是 tab 后面一行小字 |
| **导入模式自动纪要** | ✅ 修掉（导入流程压根没调 `generateSummary`，见 §4.9） |
| **运行日志 + 失败弹窗** | ✅ `logs/robin-YYYY-MM-DD.log`，按天轮转保留 7 天；纪要失败弹窗（见 §4.11、`docs/TODO.md` 第 1 条） |
| **纪要请求加固** | ✅ 空正文报错、补 `max_tokens`、加超时、兼容数组形态（见 §4.10） |
| **手动纪要刷新侧栏** | ✅ 详情页生成纪要 / 重新转写成功后调 `refreshHistory()`（见 §4.12） |
| **错误提示精简 + 打开日志文件** | ✅ 后端归类成一句人话；`open_log_file` 直接打开当前日志文件（见 §4.13） |
| **转写 / 纪要可中断** | ✅ `cancel.rs`：ASR 取消改成「按段检查」（进程内解码没有子进程可杀）、纪要丢 future；`JobPhase = "cancelled"`（见 §4.14） |
| **未转写 vs 未识别** | ✅ 索引加 `transcribed`，`SCHEMA_VERSION` 3 → 4（见 §4.15） |
| **导出 DOCX** | ✅ `export.rs`：按目标路径扩展名分流，Markdown 与 Word 内容逐节对应（见 §4.19） |
| **输出上限可配** | ✅ 分段提取原来写死 1024 → 做成 `summary_max_tokens`（默认 8192）；单段失败不再拖垮整份（见 §4.20） |
| **转写运行时换 sherpa-onnx** | ✅ 4a0c907：进程内解码 SenseVoice int8 + 语言固定 `zh`；打包四变体合并成一个 CPU 版（见 §7） |
| ~~Qwen3「准确」模式~~ | ❌ 2026-10-22 删除：慢 7 倍、模型 987 MB、CUDA 更慢，收益不成立 |
| **旧 config 闪退修复** | ✅ 四个 ASR 路径改成无条件重算，见 §4.21 |

**当前质量基线**（2026-10-21 在本机 **Rust 1.99** 上实测）：

- `cargo test --lib` → **145 passed / 0 failed**（0.5s）
- `npx tsc --noEmit` → 无错 ✅
- `npm run build` → 通过（JS 293.9 KB / CSS 26.6 KB）✅
- 转写真机实测（180 s 音频 / 40 段）：SenseVoice CPU **9.3~10.6 s**；22.7 分钟会议 52 s
- ⚠️ **GUI 手动走一遍没做**（录音 → 转写 → 生成中遮罩 → 耗时显示）：代码层过了测试与 tsc，但没人实际点过
  —— 换机器接手时第一件事就是手动点一遍

**引擎只有一个**：sherpa-onnx + SenseVoice int8，CPU 跑。`asr.rs::Backend` 枚举只剩 `Cpu`，
安装包里就是 `robin.exe` + `llama-funasr-vad.exe` + 两个 DLL + `models/`（共约 252 MB）。

---

## 3. 还没做的

1. **M5：macOS 支持**（打包 + 系统音频方案 + 图标/品牌）—— 见 §6，这是最大的一块。
2. ~~CUDA 变体~~：**已实测否掉**（GTX 1060 上 CUDA 比 CPU 慢 1.9~2.4 倍），
   结论与复现步骤全在 [`docs/CUDA实测记录.md`](docs/CUDA实测记录.md)。**不要重开这个题。**
3. **ASR 引擎插件化**：引擎是**编译期写死**的（SenseVoice 的 sherpa C API 分支在
   `asr.rs::build_recognizer` 里），换模型要改代码重打包。候选（MiMo v2.5 ASR 等）对比没做，
   见 `docs/TODO.md` 第 2 条 —— 那条明确写了「先别动手」。
4. ~~两段式精修~~：**已关闭**（Qwen3 整体删除，见 `docs/TODO.md` 第 18 条）。
5. **说话人分离**：没做。（导出已经支持 Markdown 与 Word，PDF 不做。）

已经交付、别再当成待办的：GUI 端到端验证（用户实机跑过很多轮：录音 / 导入 / 中断 / 导出都点过）、
Markdown 与 Word 导出、sherpa-onnx 迁移、**详情页后台任务跨页可见**、
**纪要历史版本（`summaries/`）**。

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

### 4.8 `tauri --config` 合并的坑（**已废止，无变体了**）

现在是单一包，不再有 `tauri.{cuda,vulkan,universal}.conf.json`。当年那两条教训留着备查：
`--config` 走 RFC 7396，**数组是整体替换不是追加**（`externalBin` 少写一个会静默丢引擎）；
**匹配不到任何文件的 glob 是硬报错**（`GlobPathNotFound`）。
真要再做多配置，先从这两条想起。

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

### 4.14 取消：现在只剩「按段检查」

- 子进程只剩 VAD 那一步（`llama-funasr-vad.exe`），仍然是 `spawn()` + `wait_with_output()`、
  登记 PID、取消时 `taskkill /F /PID`（带 `CREATE_NO_WINDOW`，否则 GUI 会闪黑框）。
- **识别阶段是进程内解码，没有子进程可杀**：取消粒度变成「一段」，每段开始前
  `cancel::is_cancelled()` 检查一次，命中就 `bail!(CANCELLED_MESSAGE)`。
  实际手感比杀进程更快（30 秒的段也就等半秒）。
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

### 4.21 GGUF 文件被当成 ONNX 加载 → **整进程 abort，不是报错**

真出过：旧 `config.json` 的 `asr_model` 指向 `sensevoice-small-q8.gguf`，而
`load()` 当年的逻辑是「文件不存在才修正」—— 那个 gguf 恰好还在，于是 sherpa 把 GGUF
喂给 onnxruntime，`onnxruntime` 直接 abort（`0xC0000409` / `ucrtbase.dll`），
转写刚开跑整个进程就消失，日志里什么都没有。

现在的解法（**别改回去**）：

- 四个 ASR 路径**无条件**按安装目录重算（它们是安装目录的派生物，不是用户配置）；
- `check_paths` 加扩展名护栏：不是 `.onnx` 直接报人话；
- 加了 panic 钩子写日志 —— release 是 `panic = "abort"`，否则崩了什么痕迹都没有。

### 4.22 改了前端必须重跑 `npm run build`，否则 exe 里是旧 `dist/`

`cargo build --release --features custom-protocol` 只是把 `dist/` **嵌进去**，不会帮你重编前端。
手敲 cargo 省下的两分钟，会以「界面改动完全不生效」的形式还回来（今天真踩了）。
日常用 `npm run build:exe`，它把 `npm run build` 串在前面。

### 4.23 ASR 线程数：默认 4，设置里四档

`num_threads` 默认 **4**，设置页可选 2 / 4 / 8 / 自动。三层夹紧在 `asr.rs::resolve_threads`：
用户值 → 不超过「核数 - 2」→ 封顶 16 → 至少 1。所以 2 核机器上填 4 也会变成 1。

实测（22.7 分钟会议，20 逻辑核）：4 线程 48.8 s / 16 线程 45.4 s，只差 7%，
CPU 从约 14 核降到 4 核。Qwen3 时代「6 线程比 4 线程慢三成」的数据在
`docs/CUDA实测记录.md` §5，那个引擎已经删了。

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
# 重编 exe（日常用这个；产物 target/release/robin.exe）
npm run build:exe

# 打安装包（只有一种形态，NSIS）
npm run build:app        # = stage:asr + tauri build

# 后端测试
cd src-tauri && cargo test --lib
```

⚠️ **改了前端（`src/`）却没重跑 `npm run build`，`cargo build` 出来的 exe 里还是旧 dist。**
`build:exe` 会把 `npm run build` 串进去，所以日常用它没问题；但如果你为了省时间手敲
`cargo build --release --features custom-protocol`，**必须先 `npm run build`**。
判断内嵌的是哪一版：`grep -qa "index-<vite 产出的 hash>" target/release/robin.exe`。

### 5.2 ⚠️ staging：ASR 运行库、模型与 VAD 工具从哪来

`npm run stage:asr`（= `scripts/stage-asr.mjs`）会去 **`vendor/`**（项目内、不入库，约 300 MB）下读：

```
vendor/runtime/funasr/llama-funasr-vad.exe          # 只出切分边界
vendor/runtime/sherpa/lib/{sherpa-onnx-c-api,onnxruntime}.{dll,lib}
vendor/models/sensevoice/{model.int8.onnx,tokens.txt}
vendor/models/funasr/fsmn-vad.gguf
vendor/models/diarization/{segmentation.int8.onnx,embedding.onnx}   # v0.3.0 说话人分离
```

`vendor/` 在 `.gitignore` 里。**换机器后这个目录是空的**，所以要么按上面的结构把文件放进去
（推荐，代码不用改），要么用 `ROBIN_SRC=<路径> npm run stage:asr` 指向同类目录。

**文件从哪下**：

| 文件 | 来源 |
|---|---|
| `llama-funasr-vad.exe` | <https://github.com/modelscope/FunASR/releases> 标签 `runtime-llamacpp-v0.2.6`，Windows **AVX2** 包（`funasr-llamacpp-windows-x64-avx2.zip`）。⚠️ 包里同目录还有个 `llama-funasr-sensevoice.exe`，**别拿错** —— 现在只用 vad 那个 |
| `model.int8.onnx` + `tokens.txt` | <https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17>（国内把域名换成 `hf-mirror.com`，快得多） |
| `fsmn-vad.gguf` | 同 FunASR 包的 `download-funasr-model.sh vad`，或 <https://huggingface.co/FunAudioLLM/fsmn-vad-GGUF> |
| sherpa 运行库 | <https://github.com/k2-fsa/sherpa-onnx/releases> 标签 **v1.13.8**，`sherpa-onnx-v1.13.8-win-x64-shared-MD-Release-lib.tar.bz2` 里 `lib/` 下的 `.dll`/`.lib` |
| `segmentation.int8.onnx` + `embedding.onnx` | 分割 <https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0>（`model.int8.onnx` 改名）；声纹 <https://huggingface.co/csukuangfj/speaker-embedding-models>（`3dspeaker_speech_eres2net_base_200k_sv_zh-cn_16k-common.onnx` 改名）。同仓库有个 4 字节之差的 `..._base_sv_zh-cn_3dspeaker_16k.onnx`，别混 |

> **版本必须对齐**：`Cargo.toml` 里的 `sherpa-onnx = "1.13"`（Cargo.lock 实锁 1.13.8）
> 与 `vendor/runtime/sherpa/lib` 里的预编译库必须是**同一版**。升级时三处一起改：
> crate 版本、库文件、`stage-asr.mjs` 的 `DLLS` 名单。

产物：`src-tauri/binaries/llama-funasr-vad-<triple>.exe`、`src-tauri/resources/models/`、
`src-tauri/resources/runtime/`，合计约 252 MB。

### 5.3 无头探针（别开 GUI 点，用这些）

```bash
cd src-tauri
cargo run --example record_probe  -- [--system] [--expect-tone]   # 真开设备录一段，校验 WAV 规格/时长/混音
cargo run --example history_probe -- <存储目录> [db路径] [关键词]  # 扫描→建索引→搜索
cargo run --example decode_probe  -- <音频文件> [out.wav]          # 打印识别到的容器 + 解码结果/错误
cargo run --example asr_probe     -- <资源目录> <音频文件>          # 打印耗时与首段
```

`history_probe` 传 db 路径时可以指向一个**副本**，用来安全地验证 schema 迁移。
`asr_probe` 的资源目录要指向一个**扁平目录**：`llama-funasr-vad.exe` + `models/{sensevoice-int8.onnx,
sensevoice-tokens.txt, fsmn-vad.gguf}` + 两个 DLL。
取 `src-tauri/target/release` 不行 —— 那里模型在 `resources/` 下、exe 在 `binaries/` 下，没摆平。
最省事的做法是直接把 `release/Robin/` 那个绿色版目录指过来。
期望输出：`实际使用：CPU`。

---

## 6. 下一站：macOS 移植（M5）—— meetily 是主要参考

### 结论先行

**不是"只替换模型、打包即可"。** 模型和 ASR 二进制是小事，**系统声音采集要重写**，这才是主要工作量。

### 6.1 ASR 引擎：sherpa-onnx 有 macOS 版（arm64 + x64 都有）

sherpa-onnx 的发布页同时提供 `macos-arm64` 与 `macos-x64` 的 shared 库，
所以 macOS 移植**不用换引擎**，把 `vendor/runtime/sherpa/lib/` 换成对应平台的
`.dylib` 即可（`Cargo.toml` 的 `sherpa-onnx` crate 本身跨平台）。

唯一的外部 exe 是 `llama-funasr-vad.exe`（只出切分边界，FunASR 的 `runtime-llamacpp-v0.2.6`
有 `funasr-llamacpp-macos-arm64.tar.gz`，**没有 Intel Mac 版**）。
在 Intel Mac 上要么拿 arm64 版转译跑，要么改用 sherpa 自带的 silero VAD
（代价：默认阈值会漏掉约 17% 真实语音，同切分下汉字少 7%，见 §5.2 与
`docs/ASR引擎与运行时选型.md`）。

### 6.2 要改什么（按工作量排序）

| # | 改动 | 说明 |
|---|---|---|
| 1 | **系统声音采集重写** | 现在靠 WASAPI loopback（cpal 里"输出设备 + `build_input_stream`"）。macOS 上 cpal **没有** loopback，必须改用 CoreAudio process tap。**参考 meetily，见 §6.4** |
| 2 | `src/config.rs` 里 `.exe` 硬编码 | `root.join("llama-funasr-vad.exe")` → 要按平台拼后缀（macOS 无后缀） |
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

## 7. 打包：只有一种形态

| | |
|---|---|
| 命令 | `npm run build:app`（= `stage:asr` + `tauri build`） |
| 产物 | `src-tauri/target/release/bundle/nsis/Robin_<版本>_x64-setup.exe` |
| 大小 | 约 252 MB |
| 内容 | `robin.exe` + `llama-funasr-vad.exe` + `sherpa-onnx-c-api.dll` + `onnxruntime.dll` + `models/` |
| 引擎 | sherpa-onnx + SenseVoice int8，**CPU**，无任何 GPU 后端 |

历史包袱（cpu / vulkan / cuda / universal 四个变体、`tauri.*.conf.json`、
`stage:cuda` 之类脚本）**已全部删除**。为什么不做 GPU 包，见
[`docs/CUDA实测记录.md`](docs/CUDA实测记录.md)：GTX 1060 上 CUDA 比 CPU 慢 1.9~2.4 倍，
不是架构不支持，是这类负载（int8 + batch=1 + 30 秒小段）本身不适合小显存 Pascal 卡。

**包里只有 SenseVoice**：模型随包，安装完即可用；没有按需下载的第二个模型，
`models/` 下只有 `sensevoice-int8.onnx`、`sensevoice-tokens.txt`、`fsmn-vad.gguf`。


### 7.4 安装路径必须全 ASCII

`productName` 是 **ASCII** 的：`Robin`（只有一个包，不再有 `Robin (Vulkan)` 之类后缀）。

NSIS 的默认安装目录是 `<base>\${productName}`（模板里 `StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"`），
所以中文 productName 会装到 `...\知更鸟\`。**中文路径传给 VAD 子进程会按 ANSI 解码成乱码，
模型直接加载不上** —— 这是改名的唯一原因。

Tauri 的 NSIS 配置里**没有** `installDir` 字段（可选项只有 `template` / `installerHooks` / `installMode` …），
想「保留中文 productName 只把目录改 ASCII」就必须自带一份 `installer.nsi` 模板，
维护成本不值 —— 所以直接让 `productName` 用英文名。**窗口标题仍是「知更鸟」**
（`app.windows[].title`，与 `productName` 无关）。

## 8. 架构速览

### 后端（`src-tauri/src/`）

| 文件 | 职责 |
|---|---|
| `lib.rs` | Tauri 命令 + 事件接线（所有 `#[tauri::command]`） |
| `asr.rs` | **VAD 切分（`llama-funasr-vad.exe` 子进程）+ sherpa-onnx 进程内解码 SenseVoice int8**；返回 `RunInfo`（后端 / 设备 / 耗时）。`Backend` 只有 `Cpu` |
| `diarize.rs` | 说话人分离：**VAD 分段切 3 秒窗口 + 3D-Speaker 声纹 + 平均链接聚类**（sherpa 整段分离只留作对照）；`assign()` 把标签按时间覆盖贴到 ASR 分段。80 分钟 67 秒，旧方案 1412 秒 |
| `jobs.rs` | 后台任务登记：同一时间只允许一个「重新转写 / 生成纪要」，`Guard` 出作用域自动清位；`manual` 区分详情页手动任务与录音流水线 |
| `audio.rs` | **容器魔数识别 + MP4/M4A 解码成 WAV**（含 HE-AAC 降级） |
| `recorder.rs` | 麦克风 + 系统声音采集，增量落 WAV |
| `mix.rs` | 离线混音（低通 + 重采样 + 软限幅） |
| `history.rs` | 会议目录清单 + SQLite 索引 + reconcile + 导出；纪要重新生成时把旧稿归档到 `summaries/`，并提供版本列表 / 读取 / 删除 |
| `session.rs` | 会议目录创建 / 命名 |
| `config.rs` | 单个 JSON 配置 + 资源路径注入；默认会议目录 = `exe_dir()/Meetings` |
| `summary.rs` | 大模型纪要（map-reduce + 进度 + **用户可自定义的提示词**） |

### 前端（`src/`）

| 文件 | 职责 |
|---|---|
| `App.tsx` | 三种视图：`record` / `settings` / `meeting` |
| `lib/session.tsx` | **长任务提升到 App 级**（切页不中断转写/纪要）；录音流水线用 `phase`，详情页手动任务用 `detailTask` + `job-started` / `job-finished` |
| `lib/api.ts` / `lib/types.ts` | 命令封装 / 类型 |
| `lib/asr.ts` | 转写结果的展示文案（`describeBackend()` / `totalSecs()`）。没有引擎选择器 |
| `lib/format.ts` | 时长 / 秒数格式化（含 `formatSeconds()`，与后端 `format_secs` 对齐） |
| `components/Sidebar.tsx` | 会议列表 + 搜索 + 任务状态条 |
| `components/RecordView.tsx` | 录音 UI（电平条 / 计时 / 暂停继续 / 停止） |
| `components/MeetingDetailView.tsx` | 会议详情：转写 tab + 纪要 tab、改名、导出、删除 |
| `components/SettingsView.tsx` | 设置（大模型 / 录音设备 / 数据与日志） |
| `components/SummaryVersionsDialog.tsx` | 纪要历史版本：查看 / 复制 / 导出 Markdown·Word / 删除 |
| `components/TranscribeOptionsDialog.tsx` | 转写前选项：是否区分说话人 + 人数；停止录音 / 导入 / 重新转写共用 |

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
> 我要做的是 <M5 macOS / 两段式精修 / 别的>。
>
> **别碰的方向**：GPU 加速（CUDA/Vulkan/DirectML）已经实测否掉，
> 数据与复现步骤在 `docs/CUDA实测记录.md` —— 想重开先读那份，别从零摸索。
>
> 想快速知道「上次改了什么、还剩什么」，直接看
> **`docs/2026-10-15-改动清单与待办.md`** —— 那一份是按需求逐条列的改动 + 待办。

**动手前先跑一遍基线**，确认起点是干净的：

```bash
cd src-tauri && cargo test --lib
cd .. && npx tsc --noEmit
```
