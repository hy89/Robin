# CUDA 实测记录：GTX 1060 6 GB（2026-10-21）

> **这是一份「已经问完、不要再问」的记录。**
> 结论是**负的**：在 sherpa-onnx + SenseVoice int8 / Qwen3-ASR 这个组合上，
> GTX 1060 的 CUDA 比 CPU 慢 1.9~2.4 倍。代码里已经没有任何 GPU 后端，
> `asr.rs` 的 `Backend` 枚举只剩 `Cpu`。
>
> 留着这份文档是为了两件事：① 换机器开发时别再花半天重跑一遍；
> ② 将来真要做「大模型 + 大 batch」的语音识别时，这里有可复用的环境搭法与判据。

---

## 1. 环境

| 项 | 值 |
|---|---|
| CPU | Intel i5-8400（6 核 6 线程，无超线程） |
| 内存 | 32 GB |
| 显卡 | NVIDIA GeForce GTX 1060 6 GB，**计算能力 6.1（Pascal）** |
| 驱动 | 572.70 |
| 操作系统 | Windows 11 x64 |
| 推理运行时 | sherpa-onnx **1.13.8**（Rust crate + 官方预编译 C API） |
| 测试音频 | `testdata/27695973327-1-30216.mp3` 前 180 秒，转 16 kHz 单声道 wav |

## 2. 结论（先看这个）

同一段 180 秒音频、同一套 VAD 切分（40 段）：

| 引擎 | CPU（4 线程） | CUDA（GTX 1060） | CUDA 慢 |
|---|---|---|---|
| SenseVoice int8（快速模式） | **9.3 s** | 17.6 s | 1.9× |
| Qwen3-ASR 0.6B int8（「准确」模式，已删除） | **61~86 s** | 147.9 s | 2.4× |

单段（10 秒）对照，含模型加载：

| | CPU | CUDA |
|---|---|---|
| 加载 | 4.4 s | 7.2 s |
| 总共 | 14.0 s | 16.3 s |
| 每段均摊（40 段时） | 1.2~2.1 s | 3.7 s |

显存峰值 **3.9 GB**（6 GB 够用，不是 OOM 导致的降级）。
`nvidia-smi` 采样到 69% 利用率的尖峰 —— **卡确实在算，不是静默回落到 CPU**。

## 3. 为什么反而更慢

三个因素叠在一起，跟「显卡好不好」关系不大：

1. **batch = 1 的自回归解码**：Qwen3 每步只算一个 token，是 1×hidden 的矩阵-向量乘。
   GPU 的收益来自大矩阵，这种形状下几千个核心基本闲置。
2. **int8 权重在 CUDA 上没有原生加速**：Pascal 无 tensor core（只有 DP4A），
   ONNX Runtime 的 CUDA EP 对量化算子覆盖也弱，实际是反量化成 fp32 再算 ——
   显存流量翻几倍，1060 的 192 GB/s 带宽全花在搬权重上。
3. **VAD 把音频切成约 30 秒一段，每段一次独立的 stream / 拷贝 / kernel 启动**：
   这部分固定开销在 GPU 上被放大（每段 1.2 s → 3.7 s）。
   **段越碎越吃亏**，而会议录音恰恰就是碎的。

补充判据：不分段的 CLI 跑 60 秒音频约 10 秒，比同长度走分段路径快得多 ——
进一步说明瓶颈在「每段的固定开销」，不在算力。

## 4. 怎么复现（换机器也照这个来）

### 4.1 下 CUDA 预编译包

```bash
# 568 MB。国内直连 GitHub 只有 ~200 KB/s，用 10 段 Range 并行能到 ~7 MB/s
U=https://github.com/k2-fsa/sherpa-onnx/releases/download/v1.13.8/sherpa-onnx-v1.13.8-cuda-12.x-cudnn-9.x-onnxruntime1.28.2-win-x64-cuda.tar.bz2
```

坑：并发太高会 `schannel: failed to receive handshake`，要留重试并补下失败分块；
`ghfast.top`（403）、`gh-proxy.com`、`github.moeyy.xyz` 三个常用镜像当时都不通。

包里的东西：`bin/onnxruntime_providers_cuda.dll`（**497 MB**，不是笔误）、
`bin/onnxruntime.dll`、`lib/sherpa-onnx-c-api.dll` 与 `.lib`、一堆 CLI 工具。
**不含** CUDA / cuDNN 运行库，要自己补。

### 4.2 补运行库（这一步最容易卡）

| 缺什么 | 症状 | 解法 |
|---|---|---|
| cuDNN 9 | 加载 provider 报 `Error 127` | 用系统已装的 `C:\Program Files\NVIDIA\CUDNN\v9.8\bin\12.8\*.dll` |
| cufft / curand | 同上 | 从 CUDA Toolkit 的 `bin\` 拷 `cufft64_11.dll`、`curand64_10.dll` |
| **cudart 版本太老** | **同上，且最难查** | 见下 |

**`Error 127` 的真正原因大概率是 cudart**：CUDA 12.4 的 `cudart64_12.dll` 缺
`cudaLibraryLoadData` / `cudaLibraryUnload` / `cudaLibraryGetKernel` /
`cudaKernelSetAttributeForDevice` 四个导出（ORT 1.28 要用）。

```bash
# 从 PyPI 拿 12.8 的 cudart（923 KB，比装整套 Toolkit 省事）
pip download --no-deps nvidia-cuda-runtime-cu12==12.8.90
# 解包后把 nvidia/cuda_runtime/bin/cudart64_12.dll 覆盖到 bin/ 下
```

**排错心得**：ORT 只会说 `Error loading onnxruntime_providers_cuda.dll But no dependency
issue could be determined`，这句话没用。真正管用的是自己解析 PE：

```python
import pefile
pe = pefile.PE("onnxruntime_providers_cuda.dll")
# ① 看 import 的 DLL 是否都能解析；② 再逐个比对被依赖 DLL 的 export 表
#    —— cudart 缺导出就是这样查出来的
```

### 4.3 不用改代码就能验（CLI）

```bash
cd <cuda包>/bin
./sherpa-onnx-offline.exe \
  --qwen3-asr-conv-frontend=<模型目录>/conv_frontend.onnx \
  --qwen3-asr-encoder=<模型目录>/encoder.int8.onnx \
  --qwen3-asr-decoder=<模型目录>/decoder.int8.onnx \
  --qwen3-asr-tokenizer=<模型目录>/tokenizer \
  --provider=cuda 某个.wav
```

`Elapsed seconds` 那一行就是耗时。**注意 CLI 不分段**，数字会比 App 里的路径好看，
不能直接拿来和 App 对比。

### 4.4 要走 Rust 路径

当时是临时加了个环境变量开关（`ROBIN_ASR_PROVIDER=cuda`）把
`OfflineRecognizerConfig.model_config.provider` 从 `"cpu"` 改成 `"cuda"`，
并把 `RunInfo.backend` 一起改掉。**这个开关已经删掉了** —— 要重跑得自己再改一遍
`asr.rs::build_recognizer`，或者直接看本文件的表，不必重跑。

## 5. 顺带否掉的另一条路：加线程

同一段录音、Qwen3、只改线程数：

| 线程 | 耗时 |
|---|---|
| 4（默认 `核数-2`） | 76 / 83 / 86 s（同配置波动约 ±10%） |
| 6（跑满 6 核） | 97 / 119 s |

**加线程反而慢三成。** 单 token 自回归是内存带宽受限，线程多了只是互相抢带宽、
扰缓存。所以 `threads()` 里 `核数-2` 的策略保留，别再试。

## 6. 对产品的结论

- **不做 CUDA 变体**，也不做 Vulkan / DirectML。安装包保持 252 MB 单 CPU 版。
- Qwen3 那条线（「准确」模式 + 两段式精修）**2026-10-22 已整体删除** —— 它连 CPU 上都要
  7 倍时间，GPU 只会更差，没有产品价值。真要提速，方向剩下两个：
  1. **换 CPU**：SenseVoice 是 compute-bound，i5-8400（2017 年的 6C6T）就是这台机器的天花板；
  2. **改切分**：段越碎，每段固定开销占比越高。VAD 合并得更合理比换硬件便宜。
- 什么时候 GPU 才值得重新考虑：模型 ≥3B 且非量化、一次前向足够长、batch 不小。
  6 GB 显存的 1060 本来就不在这个区间。
