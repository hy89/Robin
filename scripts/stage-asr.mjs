#!/usr/bin/env node
/**
 * 打包前把 vendor 里的运行时与模型摆成 Tauri 要的布局。
 *
 * 打包只有**一种**形态：SenseVoice int8 跑在 CPU 上。
 * 实测 689 秒真实会议录音 18.5 秒转完（37× 实时），没有上显卡的必要，
 * 所以不再有 cpu / vulkan / cuda / universal 之分。
 *
 * 产物：
 *   src-tauri/binaries/llama-funasr-vad-<triple>[.exe]   只用来切分（见 asr.rs）
 *   src-tauri/resources/models/                          模型与词表
 *   src-tauri/resources/runtime/                         sherpa-onnx 的两个 DLL
 *
 * 资源源目录默认是**项目内的 `vendor/`**（不入库，见 .gitignore），
 * 可用环境变量 `ROBIN_SRC` 覆盖。文件从哪下见 docs/开发与打包.md。
 */

import { execFileSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, rmSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const projectRoot = resolve(here, "..");
const sourceRoot = resolve(process.env.ROBIN_SRC || join(projectRoot, "vendor"));

const BINARIES_DIR = join(projectRoot, "src-tauri", "binaries");
const RESOURCES_DIR = join(projectRoot, "src-tauri", "resources");
const MODELS_DIR = join(RESOURCES_DIR, "models");
const RUNTIME_DIR = join(RESOURCES_DIR, "runtime");

/** VAD 工具：只出切分边界，识别交给进程内的 sherpa-onnx。 */
const VAD_NAMES = ["llama-funasr-vad.exe", "llama-funasr-vad"];
const VAD_TARGET = "llama-funasr-vad";

/** 从 vendor 拷进 resources/models/ 的文件（目标名与 config.rs 的默认值一致）。 */
const MODELS = [
  { from: join("models", "sensevoice", "model.int8.onnx"), to: "sensevoice-int8.onnx" },
  { from: join("models", "sensevoice", "tokens.txt"), to: "sensevoice-tokens.txt" },
  { from: join("models", "funasr", "fsmn-vad.gguf"), to: "fsmn-vad.gguf" },
  // 说话人分离（pyannote 分割 + 3D-Speaker 声纹），只有勾选时才用到
  { from: join("models", "diarization", "segmentation.int8.onnx"), to: "diarization-segmentation.int8.onnx" },
  { from: join("models", "diarization", "embedding.onnx"), to: "diarization-embedding.onnx" },
];

/** 运行期必须和 exe 并排的 DLL。 */
const DLLS = ["sherpa-onnx-c-api.dll", "onnxruntime.dll"];

function hostTriple() {
  const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const match = out.match(/^host:\s*(\S+)/m);
  if (!match) throw new Error("无法从 `rustc -vV` 解析 host triple");
  return match[1];
}

const mb = (bytes) => `${(bytes / 1024 / 1024).toFixed(1)} MB`;

if (!existsSync(sourceRoot)) {
  console.error(
    `找不到资源源目录：${sourceRoot}\n` +
      `默认应为项目内的 vendor/（含 runtime/ 与 models/），它不入库，换机器后需要自己放。\n` +
      `文件从哪下见 docs/开发与打包.md；也可以用 ROBIN_SRC=<路径> 指向别处的同类目录。`,
  );
  process.exit(1);
}

const vadDir = join(sourceRoot, "runtime", "funasr");
const vadSource = VAD_NAMES.map((name) => join(vadDir, name)).find(existsSync);
const dllDir = join(sourceRoot, "runtime", "sherpa", "lib");

const problems = [];
if (!vadSource) {
  problems.push(`VAD 工具：${VAD_NAMES.map((n) => join(vadDir, n)).join(" 或 ")}`);
}
for (const model of MODELS) {
  const path = join(sourceRoot, model.from);
  if (!existsSync(path)) problems.push(`模型：${path}`);
}
for (const dll of DLLS) {
  const path = join(dllDir, dll);
  if (!existsSync(path)) problems.push(`运行库：${path}`);
}
if (problems.length > 0) {
  console.error("缺少打包资源：\n" + problems.map((p) => `  ${p}`).join("\n"));
  process.exit(1);
}

const triple = hostTriple();
const exeSuffix = triple.includes("windows") ? ".exe" : "";

rmSync(BINARIES_DIR, { recursive: true, force: true });
rmSync(MODELS_DIR, { recursive: true, force: true });
rmSync(RUNTIME_DIR, { recursive: true, force: true });
mkdirSync(BINARIES_DIR, { recursive: true });
mkdirSync(MODELS_DIR, { recursive: true });
mkdirSync(RUNTIME_DIR, { recursive: true });

const vadTarget = join(BINARIES_DIR, `${VAD_TARGET}-${triple}${exeSuffix}`);
copyFileSync(vadSource, vadTarget);

let modelBytes = 0;
for (const model of MODELS) {
  const to = join(MODELS_DIR, model.to);
  copyFileSync(join(sourceRoot, model.from), to);
  modelBytes += statSync(to).size;
}

let dllBytes = 0;
for (const dll of DLLS) {
  const to = join(RUNTIME_DIR, dll);
  copyFileSync(join(dllDir, dll), to);
  dllBytes += statSync(to).size;
}

console.log(`[asr] VAD    ${VAD_TARGET}${exeSuffix}  ${mb(statSync(vadTarget).size)}`);
console.log(`[asr] 模型   ${MODELS.length} 个  ${mb(modelBytes)}`);
console.log(`[asr] 运行库 ${DLLS.join(" + ")}  ${mb(dllBytes)}`);
console.log(`[asr] 合计   ${mb(modelBytes + dllBytes + statSync(vadTarget).size)}`);
