# 知更鸟 / Robin

本地会议记录与摘要：录音（麦克风 + 电脑播放的声音）→ 本地 FunASR 转写 → 自动归档进会议历史
（可搜索、可改名、可删除、可导出 Markdown）→ 接 OpenAI 兼容端点生成会议纪要。

也能直接导入已有的音频文件（wav / mp3 / flac，以及 m4a / m4s / mp4 会自动解码），一并归档。

**音频与转写全部在本机完成，不上传任何服务器。** 模型随安装包自带，不做首次运行下载。

技术栈：Tauri 2（Rust 后端）+ Vite 8 / React 19 / TypeScript / Tailwind v4（前端）。

---

## 为什么叫「知更鸟」

中文「知更鸟」英文是 **Robin**，而 Robin 正好谐音「**知更**」—— 名字本身就是个双关：

- **知** = 知晓会议内容
- **更** = 更新摘要

最巧的是它同时还是个**真鸟名**：既指知更鸟，又直接点出「知晓 + 更新摘要」这个核心功能。
中英文都好记（知更鸟 / Robin），标识也好做 —— 一只小鸟加一道声波。

---

## 环境要求

- Windows 10/11 —— 目前只验证了 Windows；**macOS 的系统声音采集还没做**
- Node.js ≥ 20、Rust ≥ 1.90（项目用 edition 2024，版本低了编不过）
- 首次 `npm install` 拉前端依赖；Rust 侧第一次编译较慢（release + LTO 实测约 6-7 分钟）

---

## 跑起来测试（不打包）

### 方式一：开发模式（推荐，改前端自动热更新）

```bash
npm run tauri dev
```

`src-tauri/tauri.conf.json` 里配了 `beforeDevCommand: "npm run dev"`，所以这一条命令会自己把 Vite dev server（`http://localhost:1420`）拉起来，再编译并启动窗口。

- 改**前端** → 窗口里立刻刷新，不用重编
- 改 **Rust** → 自动重编并重启（第一次 1-2 分钟，之后增量很快）
- ASR 资源已在 `src-tauri/target/debug/`（`models/*.gguf` + `llama-funasr-sensevoice.exe`，
  通用版还会多一个 `llama-funasr-sensevoice-vulkan.exe`），转写可直接用

> `npm run dev:cpu` 效果一样，区别是它会先跑一次 `stage:cpu` 重新拷 ASR 文件，慢十几秒。资源没换时没必要。
> 要测通用版的「优先走 Vulkan」这条路径，用 `npm run dev:universal` —— 它带上了
> `--config tauri.universal.conf.json`；不带 `--config` 的话基座配置只把主引擎拷进 `target/debug/`，
> Vulkan 那个文件不会过去。

### 方式二：直接跑已编好的 exe（秒开）

```bash
src-tauri/target/release/robin.exe
```

这是生产形态（前端已内嵌、不依赖 dev server）。**但改完代码必须重编才生效**：

```bash
npm run build:exe
```

### 该选哪个

| 目的 | 用哪个 |
|---|---|
| 验证/调试录音、系统声音、转写功能 | 方式一（改起来快） |
| 验证最终发布形态（内嵌资源、无 dev server 依赖） | 方式二 |

两者都是真实设备采集，行为一致，区别只在资源来源。

---

## 打包安装包

四种变体，产出 NSIS 安装包到 `src-tauri/target/release/bundle/nsis/`：

```bash
npm run build:cpu        # CPU 版（任何机器都能跑，最慢）
npm run build:vulkan     # Vulkan 版（核显 / 非 NVIDIA 显卡加速）
npm run build:cuda       # CUDA 版（NVIDIA 独显，见下方架构限制）
npm run build:universal  # 通用版：内置 CPU + Vulkan，运行期自动挑
```

**实际对外只需要两个包**：

| 包 | 给谁 | 说明 |
|---|---|---|
| **通用版**（`npm run build:universal`） | 默认推荐，覆盖绝大多数机器 | 内置 **CPU + Vulkan** 两个引擎：有可用的 Vulkan 驱动就走显卡（**核显**和独显都算），没有就退回 CPU。Vulkan 跨厂商，Intel / AMD / NVIDIA 都能用 |
| **CUDA 版**（`npm run build:cuda`） | 明确知道对方是 **RTX 30 / 40 系** N 卡 | CUDA 推理，通常比 Vulkan 略快。**架构不匹配会自动退回 CPU**，见下 |

`cpu` / `vulkan` 两个单变体包保留着，用于排查问题（确认某台机器到底是哪个后端出问题），日常分发不必用。

> **命名**：通用版就是默认产品，`productName` 直接叫 `Robin`（安装包是 `Robin_0.1.0_x64-setup.exe`）；
> 只有特定版本才带括号后缀（`Robin (CUDA)` / `Robin (Vulkan)`）。
> 各变体的 `identifier` 仍然独立（`com.robin.desktop.universal` 等）——
> 它决定配置与历史数据落在哪个目录，装不同变体互不干扰。

| 变体 | 内置引擎 | 需要的源文件（`vendor/runtime/funasr/`） |
|---|---|---|
| cpu | CPU | `llama-funasr-sensevoice.exe` |
| vulkan | Vulkan | `llama-funasr-sensevoice-gpu.exe`（或 `-vulkan.exe`） |
| cuda | CUDA + cuBLAS DLL | `llama-funasr-sensevoice-cuda.exe`（**需自行提供**） |
| universal | CPU + Vulkan | 上面 CPU 与 Vulkan 两个都要 |

> **模型是同一个。** 四个变体用的是**同一份** `sensevoice-small-q8.gguf`（254 MB），
> 差别只在推理引擎（exe + 运行库）。CUDA 包体积大，是因为要带 `cublas64_13.dll` /
> `cublasLt64_13.dll`（合计约 500 MB），不是因为模型更大。

### ⚠️ CUDA 版的架构限制（实测）

官方 CUDA 构建（`funasr-llamacpp-windows-x64-cuda.zip`）**只包含计算能力 8.6 的机器码**：

```bash
grep -a -o "sm_[0-9]\{2,3\}" llama-funasr-sensevoice-cuda.exe | sort -u
# → sm_86
```

机器码不能跨主版本运行，所以：

| 显卡 | 计算能力 | CUDA 版能用吗 |
|---|---|---|
| RTX 30 系 / RTX 40 系 | 8.6 / 8.9 | ✅ |
| GTX 10 系（如 GTX 1060） | 6.1 | ❌ 退回 CPU |
| GTX 16 系 / RTX 20 系 | 7.5 | ❌ 退回 CPU |
| RTX 50 系 | 12.0 | ❌ 需要单独的 `-cuda-blackwell.zip` |

实测 GTX 1060 上跑 `--backend cuda`：

```
ggml_cuda_init: failed to initialize CUDA: (null)
CUDA backend requested, but no GPU backend is available; build with -DGGML_CUDA=ON
```

**这些卡请用通用版 / Vulkan 版** —— 实测同一段 3 分钟音频，GTX 1060 上
CPU 106 秒、Vulkan 21 秒（约 5 倍）。`npm run stage:cuda` 也会把这段提醒打出来。

想给 GTX 10/16 系、RTX 20 系做 CUDA 包，得自己用
`cmake -DGGML_CUDA=ON -DCMAKE_CUDA_ARCHITECTURES=61` 之类重新构建。
（注意要用 CUDA Toolkit **12.x**：13.0 起已移除 Maxwell / Pascal / Volta 的离线编译与库支持。）

### Vulkan 适用性（通用版 / Vulkan 版）

**Vulkan 不分核显和独显，两类都能用。** 它是 Khronos 的跨厂商 API，编出来的是 **SPIR-V 中间码**，
由各家显卡驱动在运行时翻成自己架构的机器码 —— 所以**没有 CUDA 那种「一个构建只喂一类卡」的问题**，
一个构建从 2012 年前后的老卡到最新的卡通吃。

| 厂商 | 大致从哪一代开始支持 Vulkan |
|---|---|
| **NVIDIA** | Kepler（GTX 600/700 系，2012）及以后 —— **含 GTX 10 系 Pascal** |
| **AMD** | GCN 1.0（HD 7000 / R7 200，2012）及以后 |
| **Intel** | HD 4000 / Ivy Bridge（2012）及以后，**含全部核显**；独显 Arc 也支持 |
| 其他 | Qualcomm Adreno、ARM Mali、Imagination PowerVR；Apple 走 MoltenVK 转 Metal |

两个边界，如实说明：

- NVIDIA 最新的「Vulkan **1.4 完整支持**」档只列 Turing（RTX 20 系）及以上，Pascal 不在里面。
  **但这不影响本项目**：ggml 的 Vulkan 后端只用基础的 Vulkan 1.1–1.3 计算功能，Pascal 完全够，
  实测在 GTX 1060 上正常（`ggml_vulkan: 0 = NVIDIA GeForce GTX 1060`）。
- **长期是「冻结」而不是「越来越好」**：NVIDIA 已宣布 **580 分支是最后一个支持 Maxwell / Pascal / Volta
  的驱动分支**，它是 LTS、支持到约 2028 年中。现有驱动能一直用，但不会再拿到新特性。

> 想知道某台机器实际跑在哪块卡上：录音页底部的**「上次实际使用」**会显示后端 + 设备名
> （如 `Vulkan · Intel(R) Graphics`），设置页也会显示「本包内置」哪些引擎。

### 安装目录必须全 ASCII

`productName` 是 **ASCII** 的（通用版就叫 `Robin`；只有特定版本带后缀：`Robin (Vulkan)` / `Robin (CUDA)`），
安装包默认装到 `%LOCALAPPDATA%\Robin`。

**原因**：NSIS 的默认安装目录是 `<base>\${productName}`。中文目录名（`...\知更鸟\`）传给
FunASR 子进程时会被按 ANSI 解码成乱码，模型直接加载不上。应用**窗口标题**仍是「知更鸟」
（由 `tauri.conf.json` 的 `app.windows[].title` 单独控制，与 `productName` 无关）。

`scripts/stage-asr.mjs <变体>` 按变体的 `engines` 列表把 exe 拷成
`src-tauri/binaries/<target>-<triple>.exe`；单变体包的主引擎 target 都是
`binaries/llama-funasr-sensevoice`（与基座 `tauri.conf.json` 的 `externalBin` 对齐），
通用版再多一个 `binaries/llama-funasr-sensevoice-vulkan`（写在 `tauri.universal.conf.json` 里）。

同时它会把「本包内置哪些引擎」写进 `resources/meta/asr-engines.json`。这份清单是必需的：
**主引擎的文件名不带后端后缀**（三个单变体包都叫 `llama-funasr-sensevoice.exe`），
运行时光看文件认不出它是 CPU 还是 CUDA 构建，设置页的「本包内置」只能靠它。

脚本从 **`vendor/`**（项目内，不入库）下取文件：

```
vendor/runtime/funasr/llama-funasr-sensevoice*.exe
vendor/models/funasr/sensevoice-small-q8.gguf
vendor/models/funasr/fsmn-vad.gguf
```

用环境变量 `ROBIN_SRC=<路径>` 可以指向别处的同类目录（比如你另有一份归档）。

**这些二进制和模型不在仓库里**（加起来约 800 MB），需要自己准备并放进 `vendor/`：

- 可执行文件 → <https://github.com/modelscope/FunASR/releases>（标签 `runtime-llamacpp-v0.2.6`）
- 模型 → <https://huggingface.co/FunAudioLLM/SenseVoiceSmall-GGUF>、<https://huggingface.co/FunAudioLLM/fsmn-vad-GGUF>

`vendor/` 已在 `.gitignore` 里，所以换机器时把文件按上面的结构放进去就行，不用改任何代码。

CUDA 版对应 `funasr-llamacpp-windows-x64-cuda.zip`（arch 86）或 `-cuda-blackwell.zip`（arch 120，仅 RTX 50 系），
也可以自己用 `cmake -DGGML_CUDA=ON` 构建。

CUDA 包自带 `cublas64_13.dll` / `cublasLt64_13.dll`，**必须和 exe 放同一目录**，否则目标机上启动即失败。
把 CUDA 包解压出来的 **exe 和 DLL 一起**放进 `vendor/runtime/funasr/`（exe 建议改名成
`llama-funasr-sensevoice-cuda.exe`，别和 CPU 版同名）即可 —— stage 脚本会自动把 `cublas*.dll`
和 `NVIDIA-CUDA-LICENSE.txt` 一并拷走，`tauri.cuda.conf.json` 再把它们落到 exe 同目录。

### 图标

`src-tauri/icons/` 里那套是**系统图标** —— 任务栏、Alt+Tab、安装包、桌面/开始菜单快捷方式用的。
母版是 [`public/icon.svg`](public/icon.svg)（同时也是网页 favicon，被 `index.html` 引用）。
换图标只改这一个文件，然后重刷：

```bash
npx tauri icon public/icon.svg
```

它会重写 `src-tauri/icons/` 下整套 PNG / `.ico` / `.icns`（顺带产出的 `icons/android/`、`icons/ios/`
本项目用不到，可以删）。

安装包 `setup.exe` **文件本身**的图标也来自这个 `.ico`（`tauri.conf.json` 里
`bundle.windows.nsis.installerIcon` / `uninstallerIcon`）。装完之后桌面 / 开始菜单快捷方式、任务栏、
控制面板「卸载程序」用的则是 `robin.exe` 的图标 —— 同一套，不用分别配。

> 应用**窗口内**左上角那个图标是另一回事：它在 `src/components/Logo.tsx` 里手写，
> 由 `TitleBar.tsx` 渲染，**不读任何图片文件** —— 所以它和 `src-tauri/icons/` 天然是两套东西。

---

## ⚠️ 已知坑：裸 `cargo build --release` 会产出坏 exe

**症状**：双击 exe 报 `ERR_CONNECTION_REFUSED / localhost 拒绝连接`。

**原因**：Tauri 靠 `custom-protocol` 这个 Cargo feature 区分生产/开发。

- **不带**它编译 → `tauri-build::is_dev()` 为 true → 前端资源**不内嵌**，运行期去连
  `build.devUrl`（`http://localhost:1420`）→ 没有 dev server 就是连接被拒
- `tauri build` 会自动带上它，所以打的包是对的；`cargo build --release` **不会**

**正确命令**：用 `npm run build:exe`（已带 `--features custom-protocol`），或 `tauri build`。

**不用启动界面就能判断 exe 是哪种**：

```bash
cd src-tauri
grep -qa "index-" target/release/robin.exe && echo "已内嵌前端 ✅" || echo "dev 模式，坏的 ❌"
```

两个容易误判的点：

- 搜不到**中文界面文案**是正常的 —— Tauri 默认开 `compression`，资源被 brotli 压过
  （`rounded-2xl`、`flex-col` 同样搜不到），所以只能靠资源**文件名**判断。
- 二进制里**一定**能搜到 `localhost:1420` —— 那是内嵌 config 结构体里 `devUrl` 字段的**值**，
  生产构建同样有，**不代表**会去连。`devUrl` 这个 **key** 搜不到，是因为 Rust 结构体字段名不落进字符串表。

---

## 导出：Markdown 与 Word

会议详情页点「导出」，菜单里选格式：

| 格式 | 后缀 | 适合 |
|---|---|---|
| Markdown | `.md` | 粘到笔记 / 聊天工具，或进 Git |
| Word | `.docx` | 发给别人、存档、打印 |

两边内容逐节对应：**标题 → 元信息 → 会议纪要 → 转写全文**。元信息行由
`history::export_meta()` 统一提供，不会出现「Markdown 导出了这项、Word 没导出」。

实现要点（改这块前先读）：

- 格式由**目标路径的扩展名**决定（`export::export`），后端只认路径、不认前端的按钮
- Word 版用 `docx-rs`（`--no-default-features`，不拉 image 特性）
- 样式用 Word 内置的 `Heading 1` / `Heading 2`，导航窗格才认得出层级；
  中文字体单独指定 `eastAsia="微软雅黑"`，否则汉字会掉回默认宋体
- **每开一篇列表都发一套独立编号** —— 共用一份 numbering 的话，
  「待办事项」的 1、2 和「待确认事项」的 1 会被连成 1、2、3
- 只解析纪要用得上的 markdown 形态（`#`～`###`、`-`/`*`、`1.`、`**加粗**`）；
  纪要格式是我们自己的提示词规定的，手刻通用渲染器不划算

> 认不出的后缀一律按 Markdown 导出 —— 用户把文件命名成 `.txt` 时，
> 拿到一份可读的纯文本比拿到一个打不开的二进制更合理。

---

## 功能自检（无头，不依赖界面）

录音链路有个独立的命令行探针，会真实打开音频设备、录一段、校验产物：

```bash
cd src-tauri
cargo run --example record_probe -- 8                        # 只录麦克风，8 秒（中途暂停 3 秒）
cargo run --example record_probe -- 8 --system               # 同时录系统声音
cargo run --example record_probe -- 16 --system --no-pause --expect-tone 440
```

它会打印设备清单、每秒的两路电平与时长，最后校验 WAV 规格、时长偏差；带 `--expect-tone` 时还会用
Goertzel 算法确认该频率确实出现在录音里（验证「系统声音真的混进来了、且位置正确」）。

生成测试音：

```bash
python scripts/make-tone.py tone.wav 12 440      # 12 秒 440Hz
python scripts/make-tone.py tone.wav 4 440 4 10  # 4s 静音 + 4s 音 + 10s 静音
```

参数依次是：输出路径、音的秒数、频率、**前导静音**秒数、**尾部静音**秒数。

会议历史也有一个探针，可以不开界面就验证「扫描目录 → 建索引 → 搜索」这条链路
（默认用临时数据库，不碰应用真正的 `history.db`）：

```bash
cd src-tauri
cargo run --example history_probe -- "%APPDATA%\com.robin.desktop\Meetings"
cargo run --example history_probe -- "%APPDATA%\com.robin.desktop\Meetings" "" "季度"
```

> 它会像应用启动时那样，给「有 `recording.wav` 但没有清单」的 M2 老目录补写 `metadata.json`
> （这就是 M2 → M3 的迁移）。

音频容器探针，用来确认某个文件能不能解、以及解出来的规格（会打印真实容器类型）：

```bash
cd src-tauri
cargo run --example decode_probe -- "C:/某个/录音.m4s"            # 只报告
cargo run --example decode_probe -- "C:/某个/录音.m4s" out.wav    # 顺手导出 wav 核对时长
```

调试容器用的小脚本（排「为什么这个文件转不了」时很有用）：

```bash
python scripts/mp4-boxes.py 录音.m4s     # 列出顶层 box（ftyp/moov/moof/mdat…）
python scripts/mp4-asc.py   录音.m4s     # 解出 AAC 的 AudioSpecificConfig 与 mvhd 时长
python scripts/mp4-atoms.py 录音.m4s     # 粗暴扫开头所有像 atom 名的 4 字节串（默认前 900 字节）
```

`mp4-boxes.py` 按 box 长度正经解析；`mp4-atoms.py` 不做解析，只拿正则从开头捞「看起来像 4 字母 atom 名」的串
（可带第二参数指定扫描字节数）。box 长度字段被写坏、`mp4-boxes.py` 提前跑偏时，用它可以快速看真实内容。

ASR 引擎探针，用来确认「多引擎候选」真的挑对了后端（不开界面）：

```bash
cd src-tauri
cargo run --example asr_probe -- target/release 某个.wav auto     # 通用包 → 期望 Vulkan + 显卡型号
cargo run --example asr_probe -- target/release 某个.wav cpu      # 指定后端
```

它会打印 `实际使用：Vulkan · NVIDIA GeForce GTX 1060`、`转写耗时：21.1 秒` 和首段转写 ——
设备名是从引擎 stderr 里解析出来的（`initializing vulkan backend on Vulkan0 (...)` /
`Device 0: ...`），也就是界面和 `metadata.json` 里那个 `asr_device` 的来源。
第一个参数是**资源目录**（`models/` 与 `llama-funasr-sensevoice*.exe` 所在处），
音频要能被 FunASR 直接读（wav / mp3 / flac）。

单元测试：

```bash
cd src-tauri && cargo test --lib     # 当前 147 个（含日志脱敏、取消、转写状态、DOCX 导出等）
```

---

## 出问题时先看日志

GUI 进程的 stderr 没人看得到，所以**所有排查信息都落盘**到
`<安装目录>\logs\robin-YYYY-MM-DD.log`（设置页「数据与日志 → 打开日志文件夹」）。

日志里能找到：

- **ASR**：调用引擎的完整命令行、实际选中的后端与设备、耗时
  （引擎 stderr **只在失败时**记 —— 成功时它是几万字符的进度噪音，没有任何排查价值）
- **纪要**：最终请求 URL、模型名、HTTP 状态码、`finish_reason`、响应体前 1500 字符、
  模型正文开头 200 字符、耗时；API Key 已脱敏
- 音频预处理（MP4/M4A 解码成 WAV）、导入来源、启动信息

> 日志只记**能回答一个具体排查问题**的东西。ASR 引擎一次转写的 stderr 能有 5 万字符
> （每个分段都打一遍 `building graph`），记下来只会把真正有用的那几行淹掉。

「纪要生成失败」这类错误会**弹窗**，弹窗里只显示**一句人话**
（网络错误 / 无权限 / 找不到接口 / 限流 / 服务端出错 / 超时…），
按钮直接打开**当前这个日志文件** —— 不会像以前那样把整段响应体糊在桌面上，
也不会只在页面上留一行容易被错过的黄字。

> 转写和生成纪要都能随时**停止**：录音页处理中、会议详情页的「重新转写」「生成纪要」
> 都有停止按钮。中断后按「已中断」处理，不会把会议判成失败，已有内容也不会被覆盖。

> 纪要页有「**复制纪要**」按钮（转写页对应「复制全文」），粘到飞书 / 钉钉 / 邮件里不用手动框选。
> 纪要生成时 `temperature` 固定为 0：同一份转写重复生成的结果应当一致。
> 万一模型回了「全是无」的空壳（转写 ≥ 1000 字符而纪要 < 80 字符），会自动重试一次。

---

## 配置文件与产物位置

| 内容 | 位置 |
|---|---|
| 配置文件 | `%APPDATA%\com.robin.desktop.universal\config.json`（设置页保存后生成） |
| 会议历史索引 | `%APPDATA%\com.robin.desktop.universal\history.db`（SQLite，可从会议目录重建） |
| 运行日志 | **`<安装目录>\logs\robin-YYYY-MM-DD.log`** —— 按天一个文件，默认保留 7 天 |
| 会议目录 | **`<安装目录>\Meetings\<名字>\`** —— 默认就在装程序的地方（设置页可改） |

> 这几个位置在界面上都能看到：**设置 → 数据与日志**，那里还有「打开日志文件夹」按钮。

> 会议目录默认放在**安装目录下的 `Meetings`**（不是 `%APPDATA%`）：用户一眼能找到录音，
> 而且安装目录是 ASCII 的，路径不会带中文。装到只读位置（比如手动改成 `C:\Program Files`）
> 时创建会失败，这时自动退回 `%APPDATA%\com.robin.desktop.universal\Meetings`。
> 日志目录同理退回 `%APPDATA%\com.robin.desktop.universal\logs`。
> 老版本配置里已经写死了旧的 `storage_dir`，升级后不会自动搬 —— 想搬就在设置页改一下。

一个会议目录里：

```
2026-10-13 17-32/          ← 录音：目录名就是时间戳
    recording.wav          混音后的成品
    metadata.json          会议清单（标题 / 时长 / 音频文件名）
    transcript.md          转写（转写完成后写入）
    summary.md             纪要（在详情页点「生成纪要」后写入）

周会录音/                   ← 导入：目录名取自音频文件名，重名追加 -2
    source.mp3             原音频的**副本**（归档自包含，原文件挪走也不影响）
    metadata.json          source_audio 字段记录原始路径（也用来区分「导入 / 录音」）
    transcript.md
```

> 导入时落盘用的扩展名按**识别出的真实容器**取，不跟着用户给的扩展名走 ——
> 把 `xxx.m4s` 改名成 `xxx.mp3` 再导入，归档里存的是 `source.m4a`，不再留一个撒谎的后缀。

> **「未转写」和「未识别」是两回事**：前者是还没跑过（或被中断），
> 后者是跑完了但这段录音里没有语音。侧栏分别显示「未转写」（琥珀色）和
> 「未识别」（灰色），详情页也各有各的空状态文案。

> 同时录系统声音时会先各写一份 `microphone.wav` / `system.wav`，停止后混音成 `recording.wav`
> 并删除中间文件。
>
> **会议目录是真相，`history.db` 只是索引**：在资源管理器里搬动 / 删除目录、或者改存储目录，
> 索引都会在下次扫描时自愈。反过来说，换存储目录后侧栏只显示新目录里的会议（切回去会重新出现）。

### 耗时与「实际用了哪个后端」

`metadata.json` 里额外记了四项（都可选，没有就是 `null`）：

```json
{
  "transcribe_secs": 21.1,
  "summary_secs": 8.3,
  "asr_backend": "Vulkan",
  "asr_device": "NVIDIA GeForce GTX 1060"
}
```

- `transcribe_secs` / `summary_secs` 分别是**转写**与**生成纪要**的耗时。两者是先后跑的，
  所以**总耗时 = 两者之和**（只跑了一项时总耗时就是那一项）。
- `asr_backend` / `asr_device` 记的是**这一次实际**用的后端与显卡，不是设置里那个 `auto` ——
  「自动」到底跑在哪只有引擎自己知道，所以后端把引擎 stderr 里的设备名解析出来存下。
  认不出设备名就只记后端（宁可不说，也不要说错）。
- 会议详情页显示「引擎 Vulkan · NVIDIA GeForce GTX 1060 · 转写 21.1 秒 · 纪要 8.3 秒 · 合计 29.4 秒」；
  导出 Markdown 时也会带上这几行。

---

## 目录结构

```
Robin/
├── src/                       前端（React）
│   ├── components/            RecordView（录音与转写）/ SettingsView
│   │                          Sidebar（新录音 + 会议历史列表 + 搜索 + 任务状态条）
│   │                          MeetingDetailView（会议详情：改名 / 导出 / 打开文件夹 / 删除
│   │                                              转写与纪要两个 tab、重新转写、生成纪要）
│   │                          TranscriptSegments（转写分段渲染）
│   │                          DevicePicker / AudioLevelMeter / TitleBar
│   │                          NoticeDialog（异常弹窗，带「打开日志文件夹」）
│   └── lib/                   session.tsx（任务中枢）/ api.ts（命令封装）/ types.ts / format.ts
├── public/icon.svg            应用图标母版（也是网页 favicon，被 index.html 引用）
├── src-tauri/                 Rust 后端
│   ├── src/
│   │   ├── lib.rs             Tauri 命令与事件接线
│   │   ├── recorder.rs        录音：麦克风 + WASAPI loopback 双路采集
│   │   ├── mix.rs             离线混音：软限幅 + 低通重采样 + 漂移校正
│   │   ├── history.rs         会议历史：目录扫描、SQLite 索引、搜索、改名、删除、导出
│   │   ├── audio.rs           音频容器识别（魔数）+ MP4/M4A 解码成 WAV
│   │   ├── asr.rs             调 llama-funasr-sensevoice，解析 SRT；auto 模式挑后端
│   │   ├── summary.rs         会议纪要（map-reduce 分块 + 并发限速）
│   │   ├── config.rs          配置读写
│   │   ├── logging.rs         运行日志（安装目录 logs/，按天轮转，密钥脱敏）
│   │   ├── cancel.rs          长任务中断（ASR 杀子进程 / 纪要丢 future）
│   │   ├── export.rs          会议导出（Markdown / DOCX）
│   │   └── session.rs         会议目录（每场一个文件夹）
│   ├── examples/
│   │   ├── record_probe.rs    无头录音自检探针
│   │   ├── history_probe.rs   无头会议历史自检探针
│   │   ├── decode_probe.rs    无头音频解码探针
│   │   └── asr_probe.rs       无头 ASR 探针（打印实际选中的后端）
│   └── tauri.conf.json        窗口 / 打包配置（另有 .vulkan / .cuda / .universal 覆盖文件）
├── scripts/
│   ├── stage-asr.mjs          按变体的 engines 列表拷 ASR exe（CUDA 版连 cuBLAS DLL 与 NVIDIA 许可）
│   │                          与模型，并写出 resources/meta/asr-engines.json
│   ├── make-tone.py           生成测试音（可选静音段）
│   ├── mp4-boxes.py           列 MP4 顶层 box（排容器问题时用）
│   ├── mp4-asc.py             解 AAC AudioSpecificConfig 与 mvhd 时长（同上）
│   └── mp4-atoms.py           正则扫开头像 atom 名的 4 字节串（同上，box 长度写坏时用）
├── docs/
│   ├── development-log.md     开发日志（决策、踩坑、验收记录）
│   ├── 2026-10-15-改动清单与待办.md  最近一轮的逐条改动 + 没做的事
│   └── meetily-二次开发指南.md  上游 meetily 的源码阅读笔记（本项目立项时的参考）
├── vendor/                    ASR 大文件（约 800 MB，**不入库**，见 .gitignore）
│   ├── runtime/funasr/        FunASR 引擎 exe（CPU / Vulkan / CUDA）+ cuBLAS DLL + NVIDIA 许可
│   └── models/funasr/         sensevoice-small-q8.gguf + fsmn-vad.gguf
└── testdata/                  本地测试音频（不入库）：真实人声 mp3，测 ASR 用
```

---

## 已知限制

- **macOS 系统音频未实现**，只支持麦克风。
- **WASAPI loopback 在电脑完全没出声时不投递任何数据**（不是投递静音）。已用「以麦克风为时间基准补静音」
  处理，但录音刚开始、还没出过声的**前 0.3 秒**可能与麦克风对不齐；一旦有过声音就一直对齐。
- 转写依赖随包的 FunASR exe 与 gguf 模型，**不支持**换用其他 ASR 引擎。
- **CUDA 变体有架构门槛**：官方构建只含计算能力 **8.6** 的机器码，只有 RTX 30 / 40 系能用；
  GTX 10/16 系与 RTX 20 系会**退回 CPU**（能跑但慢），RTX 50 系要单独的 blackwell 构建。
  实测 GTX 1060（6.1）报 `no GPU backend is available`。这些卡请用**通用版**（走 Vulkan，实测快 5 倍）。
  Vulkan 需要可用的 Vulkan 驱动，**核显和独显都算**，覆盖范围见「打包安装包 → Vulkan 适用性」。
- **转写速度**：同一个包内 `auto` 会按 **独显 → 核显 → CPU** 的顺序挑第一个能用的。各构建实际支持的后端（实测）：

  | 构建 | `--backend cpu` | `--backend vulkan` | `--backend cuda` |
  |---|---|---|---|
  | CPU 版 | ✅ | ❌ | ❌ |
  | Vulkan 版 | ✅ | ✅ | ❌ |
  | CUDA 版 | ✅ | ❌ | ✅（需匹配架构的 N 卡 + cuBLAS DLL） |
  | 通用版 | ✅ | ✅ | ❌ |

  CPU 后端是 ggml 自带的，所以每个构建都能兜底；Vulkan / CUDA 是可选后端，只有对应构建里才有。
  后端不匹配时运行时会在**加载模型之前**就报错退出，所以 `auto` 挨个试的代价很小。
- **实际跑在哪块卡上会显示出来**：设置里选「自动」时界面看不出结果，所以录音页与会议详情页
  会显示这一轮实际用的后端与设备名（如 `Vulkan · NVIDIA GeForce GTX 1060`）。
- 会议纪要需要自行填 OpenAI 兼容端点（URL + Key + 模型名）；不内置本地大模型。
  **「转写完成后自动生成纪要」默认关闭**：新用户还没配端点，开着只会白报错。
- **导入的音频格式**：wav / mp3 / flac 直接转写；m4a / m4s / mp4（含分片 MP4）会自动解码后转写。
  AAC-LC 与 HE-AAC(SBR) 都支持（HE-AAC 走核心层，采样率减半、高频有损，对转写够用）。
  **Ogg / 裸 AAC(ADTS) 暂不支持**，会给出明确提示让你先转码；另外 FunASR 只认这三种容器，
  所以扩展名写错也不影响 —— 一律按文件头判断。
- 导出支持 Markdown 与 Word（`.docx`）—— 会议详情页「导出」按钮里选；
  两者内容逐节对应（标题 / 元信息 / 会议纪要 / 转写全文）。没有 PDF。
- **导入外部音频会把文件拷进会议目录**（归档要自包含），大文件会多占一份空间；拷贝期间没有进度条。
- **换存储目录后，旧目录里的会议不再显示**（切回原目录会重新出现）。
- 会议列表只在启动时、以及每次录音 / 导入 / 改名 / 删除后重建索引；在资源管理器里手工新建的
  会议目录要重启应用才会出现。
