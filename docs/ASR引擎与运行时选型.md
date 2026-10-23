# ASR 引擎与运行时选型

> 2026-10-20。这一轮把「换引擎」和「换运行时」两件事分开测了：
> **引擎**是模型本身（SenseVoice / Paraformer / Nano / Qwen3 / FireRed），
> **运行时**是跑模型的那套东西（llama.cpp FunASR runtime / CrispASR / sherpa-onnx）。
> 结论是：**引擎维持 SenseVoice，运行时先不动**，等上游成熟。
>
> **更新（2026-10-21）**：运行时已经换成 **sherpa-onnx 1.13.8**（提交 4a0c907）——
> 进程内解码 SenseVoice int8、语言固定 `zh`、包体 825 MB → 252 MB，689 秒录音 34.8 s → 22.7 s。
> 本篇的引擎对比数据仍然有效（它测的是模型，不是运行时）。
> 显卡那条路同期实测否掉，见 [`CUDA实测记录.md`](CUDA实测记录.md)。
>
> **更新（2026-10-22）**：**Qwen3-ASR 不接入产品**。它曾作为「准确」模式接过一版
> （987 MB 按需下载），实测 22.7 分钟会议 52 秒 → 6.2 分钟（慢 7 倍），GTX 1060 上
> 180 秒音频 61~86 s → 147.9 s（比 CPU 还慢），已于当天整体删除。
> 本篇里 Qwen3 的数据保留，只作为「为什么没选它」的依据。

## 1. 背景

Robin 当前链路：`llama-funasr-sensevoice-avx2.exe` + SenseVoice-small q8（254 MB），
689 秒会议录音 34.8 秒跑完（19.8× 实时）。

真实录音上暴露的问题：

1. **术语错**：「啄木鸟」→「啄面上」，「扩展服务器」偶尔变「拓展服务器」
2. **噪声段漏识别**：远场、多人抢话时整句丢掉
3. **英文幻觉**：11 段纯英文垃圾（`Yeah.` `Oh.` `Okay.` `Thankyou.` `Y.`），
   甚至还有日文 `年が始場がいい。` 和粤语 `咁。`
4. **没有 ITN**：数字全是汉字（`9点58分` 而非 `09:58`），这个 SenseVoice 其实有，
   但第 3 条那些错段拉低了整体观感

其中第 3 条后来查明根因：**`llama-funasr-sensevoice.exe` 根本没有语言参数**。
SenseVoice 是多语种模型（中/英/日/韩/粤），每个 VAD 段自己猜语言，噪声段就猜飞了。
这条是运行时能力缺失，不是模型问题，也不是调参能解决的。

## 2. 测试条件

| | |
|---|---|
| 音频 | `testdata/recording.wav`，689.3 s，48 kHz 单声道，真实会议（远场 + 噪声 + 多人抢话） |
| 硬件 | Intel Core 7 250H，16 线程，32 GB，**无独立显卡**（Intel 核显） |
| 切分 | 统一用 fsmn-vad 切出的 190 段（唯一例外见各表注） |
| 语言 | `-l zh`（能指定语言的运行时都指定了） |

对照脚本：`testdata/asr-compare/`（该目录被 gitignore，不入库）。
`cnt.py` 统计字数/标点，`diff2.py` 按段做逐句 diff。

## 3. 引擎实测

### 3.1 现有运行时（llama.cpp FunASR runtime，AVX2 CPU）

| 引擎 | 量化 | 体积 | 耗时 | 汉字 | 标点 | 英文幻觉 |
|---|---|---|---|---|---|---|
| **SenseVoice** | q8_0 | 254 MB | **34.8 s** | 2218 | 297 | 11 |
| Paraformer | q8 | 226 MB | 32.6 s | 2423 | **0** | 1 |
| Fun-ASR-Nano | Q4_K_M | 916 MB | 73.3 s | 2316 | 376 | **12** |
| Fun-ASR-Nano | Q8_0 | — | 92.8 s | 2296 | 360 | — |

关键观察：

- **Paraformer 字数最多但零标点**。llama.cpp 版 FunASR runtime 没带 `ct-punc`，
  对会议纪要等于不可用。但它认对了「啄木鸟」（`啄母俩`）和「扩展服务器」8/8，
  且几乎不脑补英文（单语模型）。
- **Nano 是 LLM decoder，会编内容**。10:46 真实说的是「这样分析一遍不就行」，
  Nano 输出 `There are places you have to do.`；另有 `Oh yeah.` `Final matter.`
  `You go to it.` `It's done.` 共 12 段凭空捏造。会议纪要里**编出来的比漏掉的危险**。
- Nano Q4 与 Q8 有 139/190 段完全相同，量化损失很小，所以 Q4 就够了。

### 3.2 CrispASR 统一运行时（v0.8.43，CPU 构建）

| 引擎 | 量化 | 体积 | 耗时 | 汉字 | 标点 | 英文幻觉 | 啄木鸟 |
|---|---|---|---|---|---|---|---|
| **SenseVoice** | q4_k | **135 MB** | **26.3 s** | 2283 | 310 | **0** | ✗ |
| **Qwen3-ASR 0.6B** | q4_k | 631 MB | 111.6 s | 2256 | **433** | **0** | **✓** |
| FireRed-ASR2-AED | q4_k | 918 MB | 446 s | 2215 | 290 | 8（+7 处 `<sil>?`） | ✓ |
| Fun-ASR-Nano | q4_k | 897 MB | 87 s | **1613** | 334 | 11 | ✓ |

关键观察：

- **SenseVoice 在 CrispASR 下零幻觉**。同一段音频、同一模型、同一 q8 体积，
  换运行时后 11 段英文垃圾全部消失，`-l zh` 是唯一变量，因果明确。
- **Qwen3 是唯一同时做到零幻觉 + 啄木鸟正确 + 标点最多（433）的**。
  6:55 那段关键日志路径只有它认全：`W点儿呃，y get API杠docker三W`。
  但 CrispASR 版**丢了 ITN**（不出 `09:58`）和**热词**（`--hotwords` 只给 granite，
  `--context` 只给 vibevoice），Python 版那两个能力在这条链路上没了。
- **FireRed 拿到可打包形态，但质量掉了**。CrispASR 只实现 CTC 解码，
  官方 AED beam search 没搬，所以比 PyTorch 原版还差（见 3.3），
  另外静音段会把 `<sil>` 特殊 token 当文字输出（190 段里 7 处）。
- **Nano 在 CrispASR 下反而更差**：成句截断，内容比 llama.cpp 版少 30%。
  3:00–3:30 那段 SenseVoice 是
  `…然后其他的他们四个的手里的服都没扫，等于是只扫了百分之三四十二三十的样子。`
  Nano 只剩 `然后其他的四个的数一起扫。啊。` 后半句直接没了。
  换成更长的 VAD 段（silero 57 段）更糟：1028 汉字。

### 3.3 官方 PyTorch 实现（对照，需 Python + torch）

| 引擎 | 精度 | 体积 | 耗时 | 汉字 | 标点 | 英文幻觉 |
|---|---|---|---|---|---|---|
| FireRed-ASR2-AED | fp32 | 4.4 GB + 407 MB 标点 + 2.3 MB VAD | 603 s | 2260 | 288 | 4 |
| Qwen3-ASR 0.6B（HaujetZhao GGUF runner） | int4 ONNX + q4_k | 1.75 GB | 214 s | 2143 | 374 | 4 |

这两组数据的价值是提供「上限参考」：

- **FireRed PyTorch 版确实是质量天花板**。术语最准（`啄木鸟` 两次全对、
  6:59 的 `Web Get API` + `docker` 都摸到了、`扩展服务器` 表述完整），
  句子连贯性明显好一档（≤3 字碎片段只占 10%，SenseVoice 是 17%）。
  代价是 4.4 GB fp32 + torch 2.10 + 603 秒（RTF 0.85，一小时会议要跑 51 分钟）。
- **Qwen3 的 Python 版有 ITN**（`09:58`、`10个请求`、`3天`、`30~40`）和
  `--context` 术语偏置。这两个能力是它相对 SenseVoice 唯一的实质优势，
  但 CrispASR 那条路给不了。

### 3.4 未实跑的候选

**MiMo-ASR（小米 MiMo-V2.5-ASR）**：CrispASR 支持（`--backend mimo-asr`），
架构是 6L transformer + 36L Qwen2 LM + RVQ codec，7.5B 参数。
q4_k 权重 4.2 GB + 独立 audio tokenizer 395 MB。官方自己标注
「M1+Metal 上约 0.3× 实时」——也就是一小时会议要跑 3.3 小时，且是在 Apple GPU 上。
CPU 上无实用价值，**不接入**。

## 4. 结论

### 4.1 默认引擎：SenseVoice

在真实录音上它是**全项最优**：体积最小（135 MB）、速度最快（26.3 s）、
内容最多（2283 汉字）、唯一零幻觉。

唯一短板是「啄木鸟」认成「啄面上」。这个应该用**术语表 + 摘要阶段纠正**解决，
不值得为它让所有用户多等 4 倍时间。

### 4.2 引擎取舍

| 引擎 | 判断 | 理由 |
|---|---|---|
| SenseVoice | **保留为默认** | 全项最优，零幻觉 |
| Qwen3-ASR | 可选「高精度」，暂缓 | 啄木鸟对、标点最多、零幻觉，但慢 4.2 倍、大 4.7 倍；且 CrispASR 版丢了 ITN 和热词 |
| Paraformer | 不接入 | 零标点，与 SenseVoice 同代架构，治不了术语病 |
| Fun-ASR-Nano | 不接入 | 两个运行时下都有大量幻觉（11~12 段），CrispASR 版还成句截断 |
| FireRed-ASR2 | 不接入 | PyTorch 版质量最好但打不了包；CTC 版能打包但质量反而不如 SenseVoice，还慢 17 倍 |
| MiMo-ASR | 不接入 | 7.5B / 4.5 GB / 0.3× 实时 |

### 4.3 一条已经验证的工程事实

「切分粒度」对 SenseVoice 的影响比想象中大。同一模型、同一运行时：

| VAD | 段数 | 汉字 | 备注 |
|---|---|---|---|
| fsmn-vad | 190 | 2298 | 平均 3.6 s/段 |
| 固定 5 s 切片 | 138 | 2184 | 会切断词 |
| 内置 silero | 57 | 2137 | 平均 12 s/段，「胡涛」→「我涛」 |
| 内置 webrtc | 45 | 2108 | 更粗 |
| 内置 marblenet | 26 | 1324 | 不可用 |

**SenseVoice 是短段模型，段越长丢得越多。** 换运行时的时候这条必须保住。

## 5. 运行时三条路线

### 5.1 现状：llama.cpp FunASR runtime

- 优点：已经跑通，AVX2 构建很快（19.8× 实时），体积小（exe 1.7 MB）
- 缺点：锁死在 FunASR 一家；**没有语言参数**（11 段英文幻觉的直接原因）；
  没有热词入口；模型只能从 FunASR 系里选

### 5.2 CrispASR（`CrispStrobe/CrispASR`，MIT）

whisper.cpp 的 fork，一个二进制 **136 个后端**，覆盖我们这一路比过的全部引擎：

```
sensevoice  paraformer  funasr  fun-asr-mlt-nano  firered-asr
qwen3       glm-asr     whisper parakeet  cohere  voxtral  granite  mimo-asr
```

平台矩阵齐全，这是它最大的价值：

| 平台 | 包 |
|---|---|
| Windows | cpu 9.1 MB / cpu-legacy 8.5 / vulkan 36 / cuda 786 / cuda126 713 / cuda13 568 |
| macOS | arm64 / x86_64 / universal 各 18 MB，另有 xcframework |
| Linux | x86_64 42.8 / avx512 / arm64 / cuda / cuda13 / hip / vulkan |
| 其他 | Android arm64、WASM、Python wheel、libcrispasr 动态库 |

模型走 registry + `--auto-download`，每个后端都有 q4_k / q5_k / q8_0 / f16 四档。

**但它是单维护者项目，一天之内就踩到 5 个问题**（见下节）。
现在（0.8.43）不建议作为产品依赖。

### 5.3 sherpa-onnx（`k2-fsa/sherpa-onnx`，Apache-2.0）

next-gen Kaldi + onnxruntime 的离线语音工具包，15.4k star、2100+ commit。
功能面比 CrispASR 还宽：ASR（流式 + 离线）、TTS、说话人分离/辨认/确认、
语种识别、音频打标、VAD、语音增强、声源分离、关键词唤醒。

模型是 **ONNX int8**，覆盖 CTC / transducer 一系：

```
Zipformer（流式 + 离线）  Paraformer（large/small）  SenseVoice
Whisper  Moonshine  Dolphin  NeMo  TeleSpeech  Wenet
```

**覆盖不了 Qwen3-ASR / FireRed / MiMo** —— 这几个都是 LLM decoder，没进 ONNX 生态。

两个对我们特别重要的点：

1. **官方维护 Tauri 的预编译 demo 和 release**，x64/arm64 覆盖 Windows / macOS / Linux
2. **有独立标点模型**（`punctuation-models`），能给无标点的 CTC 模型补标点

绑定极全：C / C++ / **Rust** / Python / Go / Java / Kotlin / C# / Swift / Pascal /
Dart / Node addon / WASM / HarmonyOS。

**未验证**：SenseVoice 在这套里到底支不支持热词。README 里的热词示例是
transducer 模型（Zipformer）的，CTC 模型未必有。这条要查清楚才能下结论。

### 5.4 三条路线横向比

| | llama-funasr（现状） | CrispASR | sherpa-onnx |
|---|---|---|---|
| 模型格式 | GGUF | GGUF | ONNX int8 |
| 中文模型面 | 仅 FunASR 系 | 136 个（含 Qwen3/FireRed/MiMo） | FunASR + Zipformer + Dolphin + Whisper |
| LLM decoder 模型 | ✗ | ✓ | ✗ |
| 语言锁定 | ✗ | ✓ `-l zh` | ✓ |
| 热词 | ✗ | 仅 granite | ✓（transducer） |
| 独立标点模型 | ✗ | ✓ fireredpunc | ✓ |
| Tauri 官方支持 | 无 | 无 | **有 demo + release** |
| 成熟度 | 窄但稳定 | 新，单维护者 | **最成熟** |
| 许可 | — | MIT | Apache-2.0 |

**判断标准是一句话：要不要 Qwen3 那一类 LLM decoder 模型。**

- 要 → 只能走 CrispASR，接受它的不成熟
- 不要 → sherpa-onnx 是更稳的底子，而且有热词

## 6. CrispASR 0.8.43 踩坑记录

一天之内遇到的，都复现过：

1. **chunk 模式时间戳坏**（上游 issue #356）：自动切片时第 3 段起全部是
   `00:00:00,-10`，SRT 不可用。绕过办法是用 `--vad-import` 传显式边界。
2. **`<sil>?` 泄漏**：FireRed 在静音段把特殊 token 当文字输出，190 段里 7 处。
3. **Nano 成句截断**：`fun-asr-mlt-nano` 在 CrispASR 下内容比 llama.cpp 版少 30%。
4. **Qwen3 丢能力**：ITN 没了、热词没了（Python 版都有）。
5. **FireRed 只有 CTC**：官方 AED beam search 未实现，质量低于 PyTorch 版。

另外**GPU 不是无脑更快**：SenseVoice 在 Intel 核显 Vulkan 上 91.6 秒，
纯 CPU 只要 32.2 秒，慢 3 倍。模型只有 234 M，GPU 调度和数据搬运盖过了算力收益。
**小模型锁 CPU，大模型才开 GPU。**

## 7. 如果以后要换运行时：改造清单

记在这里，等真要动的时候不用重新想。

1. **两层枚举**：`Engine`（sensevoice / qwen3 / …）× `Device`（cpu / cuda / vulkan），
   替换现在 `asr.rs` 里的 `Backend`（那只是计算后端）
2. **两段式调用**：`llama-funasr-vad.exe`（1.6 MB 静态工具）出边界 →
   Rust 写 JSON → `crispasr --vad-import` 识别。已验证这条路径能产出与现在
   **逐字节相同**的结果
3. **模型路径查表**：按引擎索引，区分「随包」和「首次下载」两条路径
4. **读 `-of` 写出的 SRT 文件**，替代现在解析 stdout

安装包可以瘦很多：

| | 现在 | 换之后（CPU 变体） |
|---|---|---|
| 运行时 | 571 MB（大头是 CUDA DLL） | 21 MB |
| 模型 | 254 MB | 135 MB |
| 合计 | ~827 MB | **~156 MB** |

显卡自适应：装完扫一次显卡，有 NVIDIA 且驱动支持 CUDA 13 → 推荐 `cuda13` 包（568 MB）；
驱动较旧 → `cuda126`（713 MB）；Intel/AMD 核显 → `vulkan`（36 MB，但只在大模型下推荐）；
无独显 → 不推荐，保持 CPU。

## 8. 待办

- [ ] 查清 sherpa-onnx 里 SenseVoice 的能力边界：热词、时间戳、标点怎么接
- [ ] 决定要不要接 Qwen3-ASR。要 → 走 CrispASR 并等它成熟；不要 → 评估 sherpa-onnx
- [ ] 术语表 + 摘要阶段纠正，先把「啄木鸟 / 扩展服务器 / Web API」这类问题
      在现有 SenseVoice 链路上兜住
- [ ] 跟踪 CrispASR 的 issue #356 与 `<sil>` 泄漏修复

## 9. 复现方式

原始输出都在 `testdata/asr-compare/`（gitignore，不入库），
所有命令都基于仓库根的相对路径：

```bash
# 现有运行时（AVX2）
./vendor/runtime/funasr/llama-funasr-sensevoice-avx2.exe \
  -m vendor/models/funasr/sensevoice-small-q8.gguf \
  -a testdata/recording.wav --srt --vad vendor/models/funasr/fsmn-vad.gguf

# CrispASR：先出 VAD 边界
llama-funasr-vad.exe -m fsmn-vad.gguf -a testdata/recording.wav > vad.txt
# 再喂给 CrispASR（--vad-import 接收 JSON，字段见上游 docs）
crispasr.exe --backend sensevoice -m sensevoice-small-q4_k.gguf \
  -f testdata/recording.wav -l zh -t 16 --vad-import fsmn.json -osrt -of out

# 上游资产
#   CrispASR:    https://github.com/CrispStrobe/CrispASR/releases
#   模型:        https://huggingface.co/cstr （按后端名找 *-GGUF 仓库）
#   sherpa-onnx: https://github.com/k2-fsa/sherpa-onnx/releases
#   测试音频不入库，自行准备一段 10 分钟以上的真实会议录音
```
