#!/usr/bin/env node
/**
 * 把某个变体所需的 FunASR 可执行文件与模型拷到 src-tauri 的打包目录；
 * CUDA 变体还会把 cuBLAS 运行库与 NVIDIA 许可一并拷上（见下方 `dlls` / `license`）。
 *
 *   node scripts/stage-asr.mjs cpu
 *   node scripts/stage-asr.mjs vulkan
 *   node scripts/stage-asr.mjs cuda
 *   node scripts/stage-asr.mjs universal
 *
 * 每个变体由若干 `engines` 组成，每项 `{ slug, target, candidates }`：
 * 从 `candidates` 里挑第一个存在的构建，拷成 `binaries/<target>-<triple><.exe>`。
 * 单变体包（cpu / vulkan / cuda）的主引擎 target 都是 `llama-funasr-sensevoice`，
 * 与基座 tauri.conf.json 的 externalBin 对齐；每个变体再额外带一个 `-avx2` 引擎
 * （CPU 支持 AVX2 时优先用它，比通用 CPU 构建快数倍），通用包还多带一个 `-vulkan` 引擎。
 *
 * 同时把「本包内置哪些后端」写进 `resources/meta/asr-engines.json`：
 * 主引擎的文件名不带后端后缀，运行时光看文件认不出它是 CPU 还是 CUDA 构建，
 * 界面要显示「本包内置」只能靠这份清单。
 *
 * 资源源目录默认是**项目内的 `vendor/`**（不入库，见 .gitignore），可用环境变量 `ROBIN_SRC` 覆盖。
 *
 * 最后还会把 `src-tauri/target/{release,debug}/` 里**不属于当前变体**的旧引擎 / 旧 CUDA
 * 运行库清掉：Tauri 拷 `externalBin` 只新增不清理，切变体后旧文件会一直躺着。
 */

import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const projectRoot = resolve(here, "..");
const srcTauri = join(projectRoot, "src-tauri");
const sourceRoot = process.env.ROBIN_SRC
  ? resolve(process.env.ROBIN_SRC)
  : join(projectRoot, "vendor");

const RUNTIME_DIR = join(sourceRoot, "runtime", "funasr");
const MODEL_DIR = join(sourceRoot, "models", "funasr");
const BINARIES_DIR = join(srcTauri, "binaries");
const RESOURCES_DIR = join(srcTauri, "resources", "models");
const META_DIR = join(srcTauri, "resources", "meta");
/** CUDA 版的运行库与第三方许可，暂存于此；由 tauri.cuda.conf.json 拷到 exe 同目录。 */
const CUDA_DIR = join(srcTauri, "resources", "cuda");

/** 单变体包主引擎的 externalBin 基准名（不带平台后缀与 triple）。 */
const PRIMARY_TARGET = "llama-funasr-sensevoice";

/** 各变体源目录里可能出现的构建文件名，按优先级排列。 */
const CPU_NAMES = ["llama-funasr-sensevoice.exe", "llama-funasr-sensevoice"];
const AVX2_NAMES = ["llama-funasr-sensevoice-avx2.exe", "llama-funasr-sensevoice-avx2"];
const VULKAN_NAMES = ["llama-funasr-sensevoice-gpu.exe", "llama-funasr-sensevoice-vulkan.exe"];
const CUDA_NAMES = ["llama-funasr-sensevoice-cuda.exe", "llama-funasr-sensevoice-gpu-cuda.exe"];

/** 所有变体共用的 AVX2 引擎：现代 CPU 上比通用 CPU 构建快 4~5 倍。 */
const AVX2_ENGINE = {
  slug: "avx2",
  target: `${PRIMARY_TARGET}-avx2`,
  candidates: AVX2_NAMES,
};

const VARIANTS = {
  cpu: {
    label: "CPU",
    engines: [
      AVX2_ENGINE,
      { slug: "cpu", target: PRIMARY_TARGET, candidates: CPU_NAMES },
    ],
  },
  vulkan: {
    label: "Vulkan（核显 / 通用 GPU）",
    engines: [
      AVX2_ENGINE,
      { slug: "vulkan", target: PRIMARY_TARGET, candidates: VULKAN_NAMES },
    ],
  },
  cuda: {
    label: "CUDA（NVIDIA 独显）",
    engines: [
      AVX2_ENGINE,
      { slug: "cuda", target: PRIMARY_TARGET, candidates: CUDA_NAMES },
    ],
    // CUDA 版 exe 是动态链接的，必须带上 cuBLAS 运行库，否则目标机启动即失败
    // （缺 DLL → 0xc0000135）。版本号随 CUDA 版本变（cublas64_13.dll 等），用前缀匹配。
    dlls: /^cublas.*\.dll$/i,
    // 随包分发的第三方许可（cuBLAS 归 NVIDIA），同样落到 exe 同目录。
    license: "NVIDIA-CUDA-LICENSE.txt",
    // 官方构建只含一种计算能力的机器码，装到不匹配的显卡上会静默退回 CPU —— 提前说一声。
    notice:
      "官方 CUDA 构建面向计算能力 8.6（RTX 30 系）。GTX 10/16 系、RTX 20 系不匹配，" +
      "装到这些机器上 `auto` 会退回 CPU（实测 GTX 1060 报 “no GPU backend is available”）。" +
      "这些显卡请改用通用版 / Vulkan 版。",
  },
  universal: {
    label: "通用（AVX2 / Vulkan / CPU 自动；AVX2 优先，Vulkan 覆盖核显与绝大多数独显）",
    engines: [
      AVX2_ENGINE,
      { slug: "vulkan", target: `${PRIMARY_TARGET}-vulkan`, candidates: VULKAN_NAMES },
      { slug: "cpu", target: PRIMARY_TARGET, candidates: CPU_NAMES },
    ],
  },
};

const MODELS = ["sensevoice-small-q8.gguf", "fsmn-vad.gguf"];

function hostTriple() {
  const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const match = out.match(/^host:\s*(\S+)/m);
  if (!match) throw new Error("无法从 `rustc -vV` 解析 host triple");
  return match[1];
}

const mb = (bytes) => `${(bytes / 1024 / 1024).toFixed(1)} MB`;

const variantKey = (process.argv[2] || "").toLowerCase();
const variant = VARIANTS[variantKey];
if (!variant) {
  console.error(`用法：node scripts/stage-asr.mjs <${Object.keys(VARIANTS).join("|")}>`);
  process.exit(1);
}

if (!existsSync(sourceRoot)) {
  console.error(
    `找不到资源源目录：${sourceRoot}\n` +
      `默认应为项目内的 vendor/（含 runtime/funasr/ 与 models/funasr/），它不入库，换机器后需要自己放。\n` +
      `文件从哪下见 README「打包安装包」；也可以用 ROBIN_SRC=<路径> 指向别处的同类目录。`,
  );
  process.exit(1);
}

// 先把所有引擎的源文件找齐再动手拷贝：缺任何一个都直接失败，
// 免得悄悄产出「说是通用版、实际只有 CPU」的名不副实的包。
const engines = variant.engines.map((engine) => {
  const source = engine.candidates
    .map((name) => join(RUNTIME_DIR, name))
    .find((path) => existsSync(path));
  return { ...engine, source };
});
const missing = engines.filter((engine) => !engine.source);
if (missing.length > 0) {
  console.error(
    `「${variant.label}」缺少引擎可执行文件：\n` +
      missing
        .map(
          (engine) =>
            `  [${engine.slug}] ` +
            engine.candidates.map((n) => join(RUNTIME_DIR, n)).join("  或  "),
        )
        .join("\n") +
      `\n\nCUDA 版需自行构建（cmake -DGGML_CUDA=ON）或从 FunASR 发布页下载 windows-x64-cuda 包；` +
      `\n下载的包里除了 exe 还有 cuBLAS 运行库，请一并解压到同一目录。`,
  );
  process.exit(1);
}

const triple = hostTriple();
const exeSuffix = triple.includes("windows") ? ".exe" : "";

// 变体自带的提醒（目前只有 CUDA 用：它的架构限制很容易被误解成「装了就能用 N 卡」）。
if (variant.notice) {
  console.warn(`\n[${variantKey}] 注意：${variant.notice}\n`);
}

rmSync(BINARIES_DIR, { recursive: true, force: true });
rmSync(CUDA_DIR, { recursive: true, force: true });
mkdirSync(BINARIES_DIR, { recursive: true });
mkdirSync(RESOURCES_DIR, { recursive: true });
mkdirSync(META_DIR, { recursive: true });

for (const engine of engines) {
  const target = join(BINARIES_DIR, `${engine.target}-${triple}${exeSuffix}`);
  copyFileSync(engine.source, target);
  console.log(
    `[${variantKey}] 引擎 ${engine.slug} → ${target}  (${mb(statSync(target).size)})`,
  );
}

// 后端清单：运行时靠它把「本包内置哪些引擎」告诉界面。
const manifest = join(META_DIR, "asr-engines.json");
writeFileSync(manifest, `${JSON.stringify({ engines: engines.map((e) => e.slug) }, null, 2)}\n`);
console.log(
  `[${variantKey}] 引擎清单 → ${manifest}  (${engines.map((e) => e.slug).join(", ")})`,
);

// CUDA 变体：cuBLAS 运行库（必需）与第三方许可（有就带上）一起拷走，
// 由 tauri.cuda.conf.json 落到 exe 同目录。
if (variant.dlls || variant.license) {
  const extras = variant.dlls
    ? readdirSync(RUNTIME_DIR).filter((name) => variant.dlls.test(name))
    : [];
  if (variant.dlls && extras.length === 0) {
    console.error(
      `「${variant.label}」需要 cuBLAS 运行库（如 cublas64_13.dll / cublasLt64_13.dll），\n` +
        `但没有在 ${RUNTIME_DIR} 里找到。请把 CUDA 包解压出来的 DLL 和 exe 放在一起。`,
    );
    process.exit(1);
  }
  if (variant.license) {
    // 许可缺失不拦构建（自己编的 CUDA 版可能没有这个文件），但要说一声。
    if (existsSync(join(RUNTIME_DIR, variant.license))) {
      extras.push(variant.license);
    } else {
      console.warn(
        `[${variantKey}] 没找到 ${variant.license}，包里不会附带 NVIDIA 许可。`,
      );
    }
  }
  mkdirSync(CUDA_DIR, { recursive: true });
  for (const name of extras) {
    const to = join(CUDA_DIR, name);
    copyFileSync(join(RUNTIME_DIR, name), to);
    console.log(`[${variantKey}] 附加文件 → ${to}  (${mb(statSync(to).size)})`);
  }
}

for (const model of MODELS) {
  const from = join(MODEL_DIR, model);
  if (!existsSync(from)) {
    console.error(`缺少模型文件：${from}`);
    process.exit(1);
  }
  const to = join(RESOURCES_DIR, model);
  copyFileSync(from, to);
  console.log(`[${variantKey}] 模型 → ${to}  (${mb(statSync(to).size)})`);
}

// Tauri 把 `externalBin` 拷进 `target/<profile>/` 时只**新增/覆盖**，不会清掉上一次变体
// 留下的东西。切变体后（universal → cuda）旧的 `-vulkan.exe` / cuBLAS DLL 会一直躺着；
// 而且主引擎文件名各变体相同，还会出现「名字对、里面是上一个后端」的情况。
// 两者都会让「按目录找引擎」的探针（`asr_probe -- target/release`）报错后端。
// 所以以「当前变体需要什么」为准，把其余的清掉。
function dropStale(path, label) {
  try {
    rmSync(path, { force: true });
    console.log(`[${variantKey}] 清掉别的变体残留 → ${label}`);
  } catch (error) {
    // 引擎正被运行中的 app / 探针占用时会删不掉 —— 提醒即可，不拦构建。
    console.warn(`[${variantKey}] 想清掉 ${label} 但删不掉（可能正被占用）：${error.message}`);
  }
}

const expectedNames = new Set(engines.map((engine) => `${engine.target}${exeSuffix}`));
const staleMatchers = [/^llama-funasr-sensevoice/i];
if (!variant.dlls) {
  staleMatchers.push(/^cublas.*\.dll$/i, /^NVIDIA-CUDA-LICENSE\.txt$/i);
}

for (const profile of ["release", "debug"]) {
  const profileDir = join(srcTauri, "target", profile);
  if (!existsSync(profileDir)) continue;

  // 1) 不属于本变体的引擎 / CUDA 运行库。
  for (const name of readdirSync(profileDir)) {
    if (expectedNames.has(name)) continue;
    if (!staleMatchers.some((pattern) => pattern.test(name))) continue;
    dropStale(join(profileDir, name), `target/${profile}/${name}`);
  }

  // 2) 名字属于本变体、但内容还是上一个后端的构建（主引擎各变体同名，光看名字认不出）。
  for (const engine of engines) {
    const deployed = join(profileDir, `${engine.target}${exeSuffix}`);
    if (!existsSync(deployed)) continue;
    const fresh = join(BINARIES_DIR, `${engine.target}-${triple}${exeSuffix}`);
    if (readFileSync(deployed).equals(readFileSync(fresh))) continue;
    dropStale(deployed, `target/${profile}/${engine.target}${exeSuffix}（内容过期）`);
  }
}

console.log(`\n完成。接下来执行：npm run build:${variantKey}`);
