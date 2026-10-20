/**
 * 推理后端的文案与展示。
 *
 * 集中放在这里，是因为「CPU / 核显 / 独显」这三件事在设置页、录音页、会议详情页
 * 都要说清楚 —— 散着写迟早会有一处说不明白。
 */

/**
 * 单个后端的显示名。
 *
 * 注意别把「独显 / 核显」和「Vulkan / CUDA」当成同一类东西：
 * 前者是硬件，后者是 API。**Vulkan 核显和独显都能跑**，
 * 把它标成「核显专用」是错的（N 卡走 Vulkan 也完全正常）。
 */
const BACKEND_LABELS: Record<string, string> = {
  avx2: "AVX2（CPU 向量加速，现代 CPU 首选）",
  cuda: "CUDA（NVIDIA 独显，RTX 30 / 40 系）",
  vulkan: "Vulkan（显卡通用：核显、A 卡、N 卡、Intel 都行）",
  cpu: "CPU（兼容模式，老 CPU 或排查用）",
};

/** 「自动」的尝试顺序，与后端 `asr.rs::engine_candidates` 保持一致。 */
const AUTO_ORDER = ["avx2", "cuda", "vulkan", "cpu"];

/** 自动顺序里的短名，避免出现 `VULKAN` 这种全大写。 */
const BACKEND_SHORT: Record<string, string> = {
  avx2: "AVX2",
  cuda: "CUDA",
  vulkan: "Vulkan",
  cpu: "CPU",
};

/**
 * 按**本安装包实际内置的引擎**生成下拉选项。
 *
 * 以前是写死的四项，于是「CPU 版」里也躺着一个 CUDA 选项 —— 选了也没用，
 * 包里根本没有 CUDA 引擎，运行时只会失败再退回 CPU。菜单里不该出现装不上的东西。
 *
 * CPU 后端是 ggml 自带的，任何构建都有（清单里不写也一定有），所以永远列出。
 * 清单读不到时按「全都有」处理，宁可多列也别把能用的藏起来。
 */
export function backendOptions(availableBackends: string[] | undefined) {
  const available = availableBackends ?? [];
  const unknown = available.length === 0;
  const has = (slug: string) => unknown || available.includes(slug);
  const slugs = AUTO_ORDER.filter((slug) => slug === "cpu" || has(slug));
  const auto =
    slugs.length > 1
      ? `自动（依次尝试 ${slugs.map((slug) => BACKEND_SHORT[slug] ?? slug).join(" → ")}）`
      : "自动";
  return [
    { value: "auto", label: auto },
    ...slugs.map((slug) => ({ value: slug, label: BACKEND_LABELS[slug] })),
  ];
}

/**
 * CUDA 的架构限制。实测：官方 CUDA 构建只含 `sm_86` 的机器码，
 * 装到 GTX 1060（计算能力 6.1）上会直接报「no GPU backend is available」。
 */
export const CUDA_CAVEAT =
  "CUDA 引擎是按 NVIDIA 计算能力 8.6 编译的 —— 只有 RTX 30 / 40 系能用；GTX 10/16 系与 RTX 20 系不兼容（会退回 CPU），RTX 50 系要单独的 blackwell 构建。这些显卡请改用「通用版」，它走 Vulkan，核显和独显都能加速。";

/**
 * 「本包带了 CUDA 引擎，但这次没用上」的提示。
 *
 * CUDA 构建有架构门槛，显卡不匹配时会**静默**退回 CPU —— 用户只会觉得慢，
 * 不知道是卡不对。所以在「实际跑了 CPU」且设置是自动 / CUDA 时明确说一句。
 * 用户自己把后端选成 `cpu` 时不多嘴。
 */
export function cudaFallbackHint(
  availableBackends: string[] | undefined,
  setting: string | undefined,
  usedBackend: string | null | undefined,
): string | null {
  if (!availableBackends?.includes("cuda")) return null;
  if (setting !== "auto" && setting !== "cuda") return null;
  if (usedBackend !== "CPU") return null;
  return "本包含 CUDA 引擎，但这次实际跑在 CPU 上 —— 说明这块显卡与 CUDA 构建不匹配（只支持 RTX 30 / 40 系）。想用显卡请换成「通用版」（走 Vulkan，核显和独显都能加速）。";
}

/**
 * 实际使用的后端 + 设备名 → 一行可读描述。
 *
 * 后端名只说明「用什么接口」，设备名才说明「跑在哪块卡上」——
 * `Vulkan · Intel(R) UHD Graphics 630` 是核显，`Vulkan · NVIDIA GeForce GTX 1060` 是独显。
 */
export function describeBackend(
  backend: string | null | undefined,
  device: string | null | undefined,
): string {
  if (!backend) return "—";
  return device ? `${backend} · ${device}` : backend;
}

/** 转写 + 纪要的总耗时。两者是先后跑的，所以直接相加。 */
export function totalSecs(
  transcribeSecs: number | null | undefined,
  summarySecs: number | null | undefined,
): number | null {
  if (transcribeSecs == null && summarySecs == null) return null;
  return (transcribeSecs ?? 0) + (summarySecs ?? 0);
}
