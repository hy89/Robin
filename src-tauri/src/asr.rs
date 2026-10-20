//! FunASR 转写：调用随包分发的 `llama-funasr-sensevoice` 可执行文件。
//!
//! 单个后端包只带一个 exe；通用包会额外带上 `*-vulkan.exe` 兄弟文件。
//! `auto` 模式下按「GPU 兄弟文件 → 主 exe」的顺序尝试，并缓存首个可用的组合。
//! 主 exe 的后端没有写进文件名（三个单变体包都叫 `llama-funasr-sensevoice.exe`），
//! 所以对它依次试 vulkan / cuda / cpu —— 不匹配的后端会在加载模型前快速失败。

use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::Instant,
};

use crate::logging;

/// 一个转写分段（对应 SRT 的一条）。
#[derive(Debug, Clone, Serialize)]
pub struct Segment {
    /// SRT 原始序号。
    pub index: String,
    /// 时间区间，如 `00:00:01.000 --> 00:00:03.000`。
    pub range: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transcript {
    pub text: String,
    pub markdown: String,
    /// 结构化分段，供界面直接渲染。
    pub segments: Vec<Segment>,
    /// 最后一段的结束时间（秒），用于估算音频时长；无段落时为 None。
    pub duration_secs: Option<f64>,
}

/// ASR 推理后端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Backend {
    /// AVX2 向量化的 CPU 构建。比通用 CPU 构建快数倍，但要求 CPU 支持 AVX2。
    Avx2,
    Cpu,
    Vulkan,
    Cuda,
}

/// 一次转写的运行信息：实际后端、设备名、耗时。
///
/// 设置里填的是 `auto`，光看配置说不出「这次到底跑在 CPU 还是显卡上」，
/// 所以每次跑完都把真实情况记下来，落进会议清单供界面展示。
#[derive(Debug, Clone, Serialize)]
pub struct RunInfo {
    /// 实际使用的后端（不是设置里那个 `auto`）。
    pub backend: Backend,
    /// 实际跑推理的设备名，如 `NVIDIA GeForce GTX 1060`；CPU 后端没有设备名。
    pub device: Option<String>,
    /// 本次转写耗时（秒）。`auto` 模式下包含挨个试后端的那点开销。
    pub secs: f64,
}

impl RunInfo {
    /// 给界面看的完整描述，如 `Vulkan · NVIDIA GeForce GTX 1060`。
    pub fn label(&self) -> String {
        match &self.device {
            Some(device) => format!("{} · {device}", self.backend.label()),
            None => self.backend.label().to_string(),
        }
    }
}

impl Backend {
    pub fn label(&self) -> &'static str {
        match self {
            Backend::Avx2 => "AVX2",
            Backend::Cpu => "CPU",
            Backend::Vulkan => "Vulkan",
            Backend::Cuda => "CUDA",
        }
    }

    /// 后端在文件名与打包清单里的标识（`*-vulkan.exe` / `{"engines":["vulkan"]}`）。
    pub fn slug(&self) -> &'static str {
        match self {
            Backend::Avx2 => "avx2",
            Backend::Cpu => "cpu",
            Backend::Vulkan => "vulkan",
            Backend::Cuda => "cuda",
        }
    }

    /// 从 slug 还原后端；不认识就返回 `None`（清单是外部文件，不轻信）。
    fn from_slug(slug: &str) -> Option<Backend> {
        match slug {
            "avx2" => Some(Backend::Avx2),
            "cpu" => Some(Backend::Cpu),
            "vulkan" => Some(Backend::Vulkan),
            "cuda" => Some(Backend::Cuda),
            _ => None,
        }
    }

    fn as_arg(&self) -> Option<&'static str> {
        match self {
            // AVX2 是独立的 CPU 构建，没有 --backend 参数。
            Backend::Avx2 => None,
            Backend::Cpu => None, // CPU 版无需 --backend
            Backend::Vulkan => Some("vulkan"),
            Backend::Cuda => Some("cuda"),
        }
    }
}

/// 当前 CPU 是否支持 AVX2。
///
/// AVX2 构建用了 `vfmadd` / `ymm` 指令，在不支持的 CPU 上会直接触发非法指令
/// （进程崩溃），而不是像 GPU 后端那样「加载模型前快速失败」。所以必须在
/// 启动引擎之前判断，不支持就整条候选都不列出。
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub fn avx2_supported() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}

#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
pub fn avx2_supported() -> bool {
    false
}

/// 候选执行文件清单，按优先级排列：
/// `*-avx2.exe` → `*-cuda.exe` → `*-vulkan.exe` → 主 exe。
///
/// **AVX2 排在最前**：它不依赖显卡驱动，实测与核显 Vulkan 基本持平
/// （183 秒音频 10.0s vs 9.6s），但比通用 CPU 构建快 4~5 倍。
/// 放在最前是为了让核显 / 无独显的机器也有稳定速度；CPU 不支持时整条跳过。
///
/// 其余顺序保持不变：NVIDIA 卡上 CUDA 是厂商原生路径，Vulkan 覆盖更广、是兜底。
/// 卡不匹配时后端会在**加载模型之前**快速失败，所以多试一次的成本只有一次进程启动。
///
/// 主 exe 的后端在打包时没有写进文件名，所以对它依次尝试 cuda / vulkan / cpu，
/// 靠同样的「不匹配快速失败」挑出真正可用的那个。
///
/// `exists` 以闭包注入，单测可以脱离文件系统构造各种打包布局。
pub fn engine_candidates(
    resource_dir: &Path,
    primary: &Path,
    exists: impl Fn(&Path) -> bool,
) -> Vec<(Backend, PathBuf)> {
    engine_candidates_with_caps(resource_dir, primary, exists, avx2_supported())
}

/// 与 [`engine_candidates`] 相同，但显式传入 AVX2 能力，便于单测。
fn engine_candidates_with_caps(
    resource_dir: &Path,
    primary: &Path,
    exists: impl Fn(&Path) -> bool,
    supports_avx2: bool,
) -> Vec<(Backend, PathBuf)> {
    let mut candidates = Vec::new();
    let stem = primary
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("llama-funasr-sensevoice");
    // AVX2 是独立构建，只在 CPU 支持时列入候选。
    if supports_avx2 {
        let sibling = resource_dir.join(format!("{stem}-{}.exe", Backend::Avx2.slug()));
        if exists(&sibling) {
            candidates.push((Backend::Avx2, sibling));
        }
    }
    // 通用包把 GPU 构建放在主 exe 旁边，名字带后端后缀；优先用它们。
    for backend in [Backend::Cuda, Backend::Vulkan] {
        let sibling = resource_dir.join(format!("{stem}-{}.exe", backend.slug()));
        if exists(&sibling) {
            candidates.push((backend, sibling));
        }
    }
    if exists(primary) {
        for backend in [Backend::Cuda, Backend::Vulkan, Backend::Cpu] {
            candidates.push((backend, primary.to_path_buf()));
        }
    }
    candidates
}

/// 打包清单的路径（相对资源目录），由 `scripts/stage-asr.mjs` 写入。
const ENGINES_MANIFEST: &str = "meta/asr-engines.json";

/// 清单结构：`{"engines":["cpu","vulkan"]}`。
#[derive(Deserialize)]
struct EnginesManifest {
    engines: Vec<String>,
}

/// 本安装包实际内置的引擎，按清单顺序（AVX2 在前、CPU 兜底）。
///
/// 主 exe 的文件名不带后端后缀（单变体包都叫 `llama-funasr-sensevoice.exe`），
/// 光看文件认不出它是 CPU 还是 CUDA 构建，所以后端清单由打包脚本单独记一笔。
/// 读不到或读不懂清单（例如没跑过 staging 的开发环境）就返回空，界面据此不显示这一行。
///
/// AVX2 引擎在清单里，但当前 CPU 不支持时**不对外暴露** —— 否则设置页会让用户
/// 选一个一跑就崩的引擎。
pub fn packaged_backends(resource_dir: &Path) -> Vec<Backend> {
    let Ok(raw) = std::fs::read_to_string(resource_dir.join(ENGINES_MANIFEST)) else {
        return Vec::new();
    };
    match serde_json::from_str::<EnginesManifest>(&raw) {
        Ok(manifest) => manifest
            .engines
            .iter()
            .filter_map(|slug| Backend::from_slug(slug))
            .filter(|backend| *backend != Backend::Avx2 || avx2_supported())
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// `auto` 模式探测出的可用组合（进程内缓存，避免每段都重复试错）。
static AUTO_BACKEND: Mutex<Option<(Backend, PathBuf)>> = Mutex::new(None);

/// Windows 下阻止控制台程序弹出黑窗（本程序是 GUI 子系统）。
#[cfg(target_os = "windows")]
fn hide_console_window(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// 非 Windows 平台空实现，保证跨平台可编译。
#[cfg(not(target_os = "windows"))]
fn hide_console_window(_command: &mut Command) {}

pub struct AsrRunner {
    /// 主可执行文件（配置里的 `asr_executable`）；通用包里它是 CPU 构建。
    pub executable: PathBuf,
    /// 后端：`auto` / `cpu` / `vulkan` / `cuda`。
    pub backend: String,
    pub model: PathBuf,
    pub vad: PathBuf,
}

impl AsrRunner {
    /// 转写音频，返回转写结果与这次实际的运行信息（后端 / 设备 / 耗时）。
    pub fn transcribe(&self, audio: &Path) -> Result<(Transcript, RunInfo)> {
        if !self.model.is_file() {
            return Err(anyhow!("ASR 模型不存在：{}", self.model.display()));
        }
        let candidates = self.candidates();
        if candidates.is_empty() {
            return Err(anyhow!(
                "没有找到可用的 ASR 可执行文件：{}",
                self.executable.display()
            ));
        }
        logging::info(format!(
            "转写开始：音频={} 模型={} 后端设置={}",
            audio.display(),
            self.model.display(),
            self.backend
        ));
        // 计时把「挨个试后端」的开销也算进去 —— 用户看到的「转写耗时」
        // 就是从点下按钮到出结果的全部等待时间。
        let started = Instant::now();
        let outcome = match self.backend.as_str() {
            "avx2" => self.run_one(Backend::Avx2, &candidates, audio),
            "cpu" => self.run_one(Backend::Cpu, &candidates, audio),
            "vulkan" => self.run_one(Backend::Vulkan, &candidates, audio),
            "cuda" => self.run_one(Backend::Cuda, &candidates, audio),
            _ => self.transcribe_auto(&candidates, audio),
        };
        let secs = started.elapsed().as_secs_f64();
        match &outcome {
            Ok((transcript, backend, device)) => logging::info(format!(
                "转写完成：后端={}{} 分段={} 耗时={secs:.1}s",
                backend.label(),
                device
                    .as_deref()
                    .map(|name| format!(" · {name}"))
                    .unwrap_or_default(),
                transcript.segments.len(),
            )),
            Err(error) => logging::error(format!(
                "转写失败（耗时 {secs:.1}s）：{error:#}"
            )),
        }
        let (transcript, backend, device) = outcome?;
        Ok((
            transcript,
            RunInfo {
                backend,
                device,
                secs,
            },
        ))
    }

    /// 当前资源目录下实际可用的执行文件候选。
    fn candidates(&self) -> Vec<(Backend, PathBuf)> {
        engine_candidates(&crate::config::resource_dir(), &self.executable, |path| {
            path.is_file()
        })
    }

    /// 显式指定后端：取候选清单里第一个匹配的（GPU 兄弟文件优先于主 exe）。
    fn run_one(
        &self,
        backend: Backend,
        candidates: &[(Backend, PathBuf)],
        audio: &Path,
    ) -> Result<(Transcript, Backend, Option<String>)> {
        let (found, executable) = candidates
            .iter()
            .find(|(candidate, _)| *candidate == backend)
            .ok_or_else(|| {
                anyhow!(
                    "本安装包没有 {} 后端：{}",
                    backend.label(),
                    self.executable.display()
                )
            })?;
        let (transcript, device) = self.run(*found, executable, audio)?;
        Ok((transcript, *found, device))
    }

    /// `auto`：优先复用已探测到的组合；否则按候选清单顺序依次尝试。
    fn transcribe_auto(
        &self,
        candidates: &[(Backend, PathBuf)],
        audio: &Path,
    ) -> Result<(Transcript, Backend, Option<String>)> {
        let cached = AUTO_BACKEND.lock().unwrap().clone();
        if let Some((backend, executable)) = cached {
            if let Ok((transcript, device)) = self.run(backend, &executable, audio) {
                return Ok((transcript, backend, device));
            }
        }
        let mut last_error: Option<anyhow::Error> = None;
        for (backend, executable) in candidates {
            // 用户已经按了「停止」就别再换下一个后端试了 —— 那只会让「已中断」
            // 变成一个还在跑的新任务。
            if crate::cancel::is_cancelled() {
                return Err(anyhow!(crate::cancel::CANCELLED_MESSAGE));
            }
            match self.run(*backend, executable, audio) {
                Ok((transcript, device)) => {
                    *AUTO_BACKEND.lock().unwrap() = Some((*backend, executable.clone()));
                    return Ok((transcript, *backend, device));
                }
                Err(error) => {
                    // 取消导致的「失败」不是后端不可用，别拿它去试下一个。
                    if crate::cancel::is_cancelled() {
                        return Err(anyhow!(crate::cancel::CANCELLED_MESSAGE));
                    }
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("FunASR 转写失败：没有可用的后端")))
    }

    /// 用指定后端、指定可执行文件跑一次转写。
    ///
    /// 顺带从 stderr 里认一下这次到底用了哪块显卡（见 `parse_device`）——
    /// 「实际跑在核显还是独显上」只有引擎自己知道。
    fn run(
        &self,
        backend: Backend,
        executable: &Path,
        audio: &Path,
    ) -> Result<(Transcript, Option<String>)> {
        if !executable.is_file() {
            return Err(anyhow!(
                "ASR 可执行文件不存在：{}",
                executable.display()
            ));
        }
        let mut command = Command::new(executable);
        command.args([
            "-m",
            self.model.to_str().context("模型路径无效")?,
            "-a",
            audio.to_str().context("录音路径无效")?,
            "--srt",
        ]);
        if self.vad.is_file() {
            command.args(["--vad", self.vad.to_str().context("VAD 路径无效")?]);
        }
        if let Some(arg) = backend.as_arg() {
            command.args(["--backend", arg]);
        }
        hide_console_window(&mut command);
        // 命令行与 stderr 都记下来：排查「这台机器到底试了哪个后端、引擎说了什么」
        // 全靠它们，而打包后 stderr 没有任何人看得到。
        logging::info(format!(
            "调用 ASR 引擎（{}）：{}",
            backend.label(),
            describe_command(&command)
        ));
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("启动 FunASR runtime 失败")?;
        // 登记 PID：用户点「停止」时要按它把引擎杀掉 ——
        // `wait_with_output` 会一直等到子进程自己退出，光把 future 丢掉
        // 是停不下一个正在推理的 exe 的。
        crate::cancel::register_child(child.id());
        let output = child.wait_with_output();
        crate::cancel::clear_child();
        let output = output.context("等待 FunASR 进程失败")?;

        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        // 被中断时进程是被强杀的，退出码必然非零 —— 先判取消，别把它报成「转写失败」。
        if crate::cancel::is_cancelled() {
            logging::warn(format!("转写被用户中断（{}）", backend.label()));
            return Err(anyhow!(crate::cancel::CANCELLED_MESSAGE));
        }
        if !output.status.success() {
            logging::error(format!(
                "ASR 引擎退出码非零（{}）：{stderr}",
                backend.label()
            ));
            return Err(anyhow!(
                "FunASR 转写失败（{}）：{}",
                backend.label(),
                stderr
            ));
        }
        let srt = String::from_utf8(output.stdout).context("FunASR 输出不是 UTF-8")?;
        // **成功时不落 stderr。**
        //
        // 实测一次 258 段的转写，stderr 有 **50611 字符** —— 每个 VAD 分段都打一遍
        // `[sensevoice] building graph … allocating graph … compute complete`，
        // 对排查没有任何增量价值，却能把日志冲爆（一天下来几十 MB）。
        //
        // 用户真正需要知道的「用了哪个引擎、哪块卡」已经由 `RunInfo` 带出来，
        // 落在「转写完成：后端=Vulkan · NVIDIA GeForce GTX 1060」那一行里了。
        // 完整 stderr 只在**失败**时记（见上面的 error 分支）—— 那时它才是关键证据。
        Ok((parse_srt(&srt), parse_device(&stderr)))
    }
}

/// 把 `Command` 还原成一行可读的命令行，写进日志用。
///
/// 刻意**不加引号**：路径里有没有空格、参数到底传了什么，原样记下来最好排查。
fn describe_command(command: &Command) -> String {
    let program = command.get_program().to_string_lossy().to_string();
    let args = command
        .get_args()
        .map(|arg| arg.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(" ");
    if args.is_empty() {
        program
    } else {
        format!("{program} {args}")
    }
}

/// 从引擎的 stderr 里认出它实际用了哪块显卡。
///
/// - Vulkan 构建：`initializing vulkan backend on Vulkan0 (NVIDIA GeForce GTX 1060)`
/// - CUDA 构建：`  Device 0: NVIDIA GeForce RTX 3080, compute capability 8.6, VMM: yes`
/// - CPU 构建：不打印设备信息
///
/// 认不出来就返回 `None` —— 宁可只说「CPU」，也不要说错设备。
/// 多卡机器上认的是 0 号设备（引擎默认也是它）。
fn parse_device(stderr: &str) -> Option<String> {
    for line in stderr.lines() {
        let line = line.trim();
        // Vulkan：设备名被**一对**括号包在行尾（`... on Vulkan0 (NAME)`）。
        // 取「第一个 `(` 到最后一个 `)`」—— 名字本身可能带括号
        // （`Intel(R) Graphics`），挨个找第一个 `)` 会把它切成 `Intel(R`；
        // 而 rfind('(') 又会把名字里的 `(` 当成起点，切成 `R) Graphics`。
        // 行首那段固定文案不含括号，所以这样切才是对的。
        if line.starts_with("initializing vulkan backend") {
            if let (Some(start), Some(end)) = (line.find('('), line.rfind(')')) {
                if start < end {
                    let name = line[start + 1..end].trim();
                    if !name.is_empty() {
                        return Some(name.to_string());
                    }
                }
            }
        }
        // CUDA：`Device 0: 名字, compute capability …`，名字到第一个逗号为止
        if let Some(rest) = line.strip_prefix("Device 0:") {
            let name = rest.split(',').next().unwrap_or("").trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// 解析 FunASR 输出的 SRT。
///
/// FunASR 的输出使用 CRLF（`\r\n`）换行、块之间以 `\r\n\r\n` 分隔，
/// 因此这里按行扫描而不是按空行切块——否则整份字幕会被并成一段。
pub fn parse_srt(srt: &str) -> Transcript {
    let lines: Vec<&str> = srt.lines().map(str::trim).collect();
    let mut sections: Vec<(String, String, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].is_empty() {
            i += 1;
            continue;
        }
        // 块首：纯数字的序号行
        if lines[i].parse::<usize>().is_err() {
            i += 1;
            continue;
        }
        let index = lines[i].to_string();
        // 序号行之后（跳过空行）应是时间区间行
        let mut range_at = i + 1;
        while range_at < lines.len() && lines[range_at].is_empty() {
            range_at += 1;
        }
        if range_at >= lines.len() || !lines[range_at].contains("-->") {
            i += 1;
            continue;
        }
        let range = lines[range_at].to_string();
        // 收集正文，直到下一个块首（纯数字行 + 紧跟时间区间行）
        let mut cursor = range_at + 1;
        let mut parts: Vec<&str> = Vec::new();
        while cursor < lines.len() {
            let current = lines[cursor];
            if current.is_empty() {
                cursor += 1;
                continue;
            }
            if current.parse::<usize>().is_ok() {
                let mut next = cursor + 1;
                while next < lines.len() && lines[next].is_empty() {
                    next += 1;
                }
                if next < lines.len() && lines[next].contains("-->") {
                    break;
                }
            }
            parts.push(current);
            cursor += 1;
        }
        let text = parts.join(" ");
        if !text.is_empty() {
            sections.push((index, range, text));
        }
        i = cursor;
    }

    let text = sections
        .iter()
        .map(|(_, _, value)| value.as_str())
        .collect::<Vec<_>>()
        .join("\n");

    let mut markdown = String::new();
    let mut segments = Vec::new();
    for (index, range, value) in &sections {
        let display_range = range.replace(',', ".");
        markdown.push_str(&format!("**{} · {}**\n{}\n\n", index, display_range, value));
        segments.push(Segment {
            index: index.clone(),
            range: display_range,
            text: value.clone(),
        });
    }
    let duration_secs = sections
        .last()
        .and_then(|(_, range, _)| range.split("-->").nth(1))
        .and_then(timestamp_to_secs);
    Transcript {
        text,
        markdown,
        segments,
        duration_secs,
    }
}

/// 把 `parse_srt` 生成的 markdown 还原成分段。
///
/// 详情页要从磁盘上的 `transcript.md` 读回结构化分段；格式与生成端一一对应，
/// 配了 round-trip 单测保证两边不会走偏。
pub fn parse_markdown(markdown: &str) -> Vec<Segment> {
    let normalized = markdown.replace("\r\n", "\n");
    let mut segments = Vec::new();
    for block in normalized.split("\n\n") {
        let block = block.trim_matches('\n');
        if block.is_empty() {
            continue;
        }
        let mut lines = block.lines();
        let Some(header) = lines.next() else { continue };
        // 块首形如 `**1 · 00:00:01.000 --> 00:00:03.000**`
        let Some(inner) = header
            .trim()
            .strip_prefix("**")
            .and_then(|rest| rest.strip_suffix("**"))
        else {
            continue;
        };
        let Some((index, range)) = inner.split_once(" · ") else {
            continue;
        };
        let text = lines.collect::<Vec<_>>().join("\n").trim().to_string();
        if text.is_empty() {
            continue;
        }
        segments.push(Segment {
            index: index.trim().to_string(),
            range: range.trim().to_string(),
            text,
        });
    }
    segments
}

/// 把 SRT 时间戳（`HH:MM:SS,mmm`）转成秒。
fn timestamp_to_secs(value: &str) -> Option<f64> {
    let normalized = value.trim().replace(',', ".");
    let mut parts = normalized.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只带主 exe（三个单变体包都长这样）：依次试三种后端参数。
    #[test]
    fn candidates_with_only_primary_try_every_backend() {
        let dir = Path::new("C:/pkg");
        let primary = dir.join("llama-funasr-sensevoice.exe");
        let candidates = engine_candidates(dir, &primary, |path| path == primary.as_path());

        let labels: Vec<(Backend, &Path)> = candidates
            .iter()
            .map(|(backend, path)| (*backend, path.as_path()))
            .collect();
        assert_eq!(
            labels,
            vec![
                (Backend::Cuda, primary.as_path()),
                (Backend::Vulkan, primary.as_path()),
                (Backend::Cpu, primary.as_path()),
            ]
        );
    }

    /// AVX2 排在所有 GPU 候选之前；CPU 不支持时整条跳过。
    #[test]
    fn candidates_prefer_avx2_only_when_supported() {
        let dir = Path::new("C:/pkg");
        let primary = dir.join("llama-funasr-sensevoice.exe");
        let avx2 = dir.join("llama-funasr-sensevoice-avx2.exe");
        let exists = |path: &Path| path == avx2.as_path() || path == primary.as_path();

        let supported = engine_candidates_with_caps(dir, &primary, exists, true);
        assert_eq!(supported[0], (Backend::Avx2, avx2.clone()));
        assert_eq!(supported.len(), 4); // avx2 + 主 exe 的 cuda / vulkan / cpu

        let unsupported = engine_candidates_with_caps(dir, &primary, exists, false);
        assert!(unsupported
            .iter()
            .all(|(backend, _)| *backend != Backend::Avx2));
        assert_eq!(unsupported.len(), 3);
    }

    /// 通用包：`*-vulkan.exe` 排在主 exe 之前，GPU 能用就不回退到 CPU。
    #[test]
    fn candidates_prefer_gpu_sibling_over_primary() {
        let dir = Path::new("C:/pkg");
        let primary = dir.join("llama-funasr-sensevoice.exe");
        let vulkan = dir.join("llama-funasr-sensevoice-vulkan.exe");
        let candidates = engine_candidates(dir, &primary, |path| {
            path == vulkan.as_path() || path == primary.as_path()
        });

        assert_eq!(candidates[0], (Backend::Vulkan, vulkan.clone()));
        assert_eq!(candidates[1], (Backend::Cuda, primary.clone()));
        assert_eq!(candidates.len(), 4);
        // 最后一个候选必须是 CPU 兜底，保证没有 GPU 时仍能出结果。
        assert_eq!(candidates[3].0, Backend::Cpu);
    }

    /// CPU + Vulkan + CUDA 三个都带：顺序为 cuda 兄弟 → vulkan 兄弟 → 主 exe。
    #[test]
    fn candidates_order_all_siblings_before_primary() {
        let dir = Path::new("C:/pkg");
        let primary = dir.join("llama-funasr-sensevoice.exe");
        let vulkan = dir.join("llama-funasr-sensevoice-vulkan.exe");
        let cuda = dir.join("llama-funasr-sensevoice-cuda.exe");
        let candidates = engine_candidates(dir, &primary, |path| {
            path == vulkan.as_path() || path == cuda.as_path() || path == primary.as_path()
        });

        let order: Vec<(Backend, &Path)> = candidates
            .iter()
            .map(|(backend, path)| (*backend, path.as_path()))
            .collect();
        assert_eq!(
            order,
            vec![
                (Backend::Cuda, cuda.as_path()),
                (Backend::Vulkan, vulkan.as_path()),
                (Backend::Cuda, primary.as_path()),
                (Backend::Vulkan, primary.as_path()),
                (Backend::Cpu, primary.as_path()),
            ]
        );
    }

    /// 什么都没打包：候选为空，由调用方给出可读错误。
    #[test]
    fn candidates_are_empty_when_nothing_exists() {
        let dir = Path::new("C:/pkg");
        let primary = dir.join("llama-funasr-sensevoice.exe");
        assert!(engine_candidates(dir, &primary, |_| false).is_empty());
    }

    #[test]
    fn backend_slugs_roundtrip() {
        for backend in [
            Backend::Avx2,
            Backend::Cpu,
            Backend::Vulkan,
            Backend::Cuda,
        ] {
            assert_eq!(Backend::from_slug(backend.slug()), Some(backend));
        }
        // 清单是外部文件，不认识的 slug 要被忽略而不是 panic。
        assert_eq!(Backend::from_slug("rocm"), None);
    }

    #[test]
    fn parses_the_vulkan_device_name_out_of_stderr() {
        // 真实输出（GTX 1060 + Intel 核显双 Vulkan 设备）
        let stderr = "ggml_vulkan: Found 2 Vulkan devices:\n\
                      ggml_vulkan: 0 = NVIDIA GeForce GTX 1060 (NVIDIA) | uma: 0 | fp16: 0\n\
                      ggml_vulkan: 1 = Intel(R) UHD Graphics 630 (Intel Corporation) | uma: 1\n\
                      initializing vulkan backend on Vulkan0 (NVIDIA GeForce GTX 1060)\n\
                      vulkan backend ready on Vulkan0\n";
        assert_eq!(
            parse_device(stderr).as_deref(),
            Some("NVIDIA GeForce GTX 1060")
        );
    }

    /// 设备名自己带括号时必须完整保留 —— `Intel(R) Graphics` 不能变成 `Intel(R`。
    #[test]
    fn keeps_parentheses_inside_the_vulkan_device_name() {
        for name in ["Intel(R) Graphics", "Intel(R) UHD Graphics 630"] {
            let stderr = format!(
                "ggml_vulkan: Found 1 Vulkan devices:\n\
                 initializing vulkan backend on Vulkan0 ({name})\n\
                 vulkan backend ready on Vulkan0\n"
            );
            assert_eq!(parse_device(&stderr).as_deref(), Some(name));
        }
    }

    #[test]
    fn parses_the_cuda_device_name_out_of_stderr() {
        let stderr = "ggml_cuda_init: found 1 CUDA devices:\n  \
                      Device 0: NVIDIA GeForce RTX 3080, compute capability 8.6, VMM: yes\n";
        assert_eq!(
            parse_device(stderr).as_deref(),
            Some("NVIDIA GeForce RTX 3080")
        );
    }

    #[test]
    fn a_cpu_run_reports_no_device() {
        // CPU 构建只打印进度，没有任何设备信息 —— 这时就该老实说「CPU」。
        let stderr = "[sensevoice] graph allocated\n[sensevoice] done 105.41s\n";
        assert_eq!(parse_device(stderr), None);
    }

    #[test]
    fn run_info_label_falls_back_to_the_bare_backend() {
        let with_device = RunInfo {
            backend: Backend::Vulkan,
            device: Some("NVIDIA GeForce GTX 1060".into()),
            secs: 21.1,
        };
        assert_eq!(with_device.label(), "Vulkan · NVIDIA GeForce GTX 1060");

        let cpu = RunInfo {
            backend: Backend::Cpu,
            device: None,
            secs: 106.0,
        };
        assert_eq!(cpu.label(), "CPU");
    }

    #[test]
    fn parses_srt_into_markdown_and_plain_text() {
        let transcript = parse_srt("1\n00:00:01,000 --> 00:00:03,000\n大家好\n\n2\n00:00:04,000 --> 00:00:05,000\n开始会议\n");
        assert_eq!(transcript.text, "大家好\n开始会议");
        assert!(transcript.markdown.contains("大家好"));
        assert!(transcript
            .markdown
            .contains("00:00:01.000 --> 00:00:03.000"));
    }

    #[test]
    fn parses_crlf_srt_into_separate_sections() {
        // FunASR 真实输出：CRLF 换行，块之间以 \r\n\r\n 分隔
        let srt = "1\r\n00:00:00,000 --> 00:00:02,910\r\n我。\r\n\r\n2\r\n00:00:11,320 --> 00:00:41,320\r\n服务以及\r\n";
        let transcript = parse_srt(srt);
        assert_eq!(transcript.text, "我。\n服务以及");
        assert!(transcript
            .markdown
            .contains("**1 · 00:00:00.000 --> 00:00:02.910**"));
        assert!(transcript
            .markdown
            .contains("**2 · 00:00:11.320 --> 00:00:41.320**"));
        // 序号/时间不再混入正文
        assert!(!transcript.text.contains("00:00:"));
    }

    #[test]
    fn parses_srt_without_blank_lines_between_blocks() {
        // 极端情况：块之间没有空行，仅靠「序号行 + 时间行」识别块首
        let srt = "1\r\n00:00:00,000 --> 00:00:02,000\r\n第一段\r\n2\r\n00:00:02,000 --> 00:00:04,000\r\n第二段\r\n";
        let transcript = parse_srt(srt);
        assert_eq!(transcript.text, "第一段\n第二段");
    }

    #[test]
    fn reports_duration_from_last_timestamp() {
        let srt = "1\r\n00:00:00,000 --> 00:00:02,910\r\n甲\r\n\r\n2\r\n00:01:00,000 --> 00:01:04,330\r\n乙\r\n";
        let transcript = parse_srt(srt);
        assert_eq!(transcript.duration_secs, Some(64.33));
    }

    #[test]
    fn markdown_roundtrips_back_into_segments() {
        let srt = "1\r\n00:00:00,000 --> 00:00:02,910\r\n我。\r\n\r\n2\r\n00:00:11,320 --> 00:00:41,320\r\n服务以及\r\n";
        let transcript = parse_srt(srt);
        let parsed = parse_markdown(&transcript.markdown);

        assert_eq!(parsed.len(), transcript.segments.len());
        for (original, restored) in transcript.segments.iter().zip(&parsed) {
            assert_eq!(restored.index, original.index);
            assert_eq!(restored.range, original.range);
            assert_eq!(restored.text, original.text);
        }
    }

    #[test]
    fn markdown_parser_skips_blocks_that_are_not_segments() {
        let segments =
            parse_markdown("随便写的一行\n\n**3 · 00:00:01.000 --> 00:00:02.000**\n正文\n\n");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].index, "3");
        assert_eq!(segments[0].text, "正文");
    }

    #[test]
    fn markdown_parser_handles_crlf_files() {
        let markdown = "**1 · 00:00:01.000 --> 00:00:02.000**\r\n正文\r\n\r\n";
        let segments = parse_markdown(markdown);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].text, "正文");
    }

    /// 日志里要能看出「到底把什么参数传给了引擎」。
    #[test]
    fn describe_command_keeps_program_and_every_argument() {
        let mut command = Command::new("C:/pkg/llama-funasr-sensevoice.exe");
        command.args(["-m", "C:/pkg/models/sensevoice.gguf", "-a", "C:/临时/录音.wav"]);
        command.args(["--srt", "--vad", "C:/pkg/models/fsmn-vad.gguf"]);
        command.args(["--backend", "vulkan"]);

        let described = describe_command(&command);
        assert!(described.starts_with("C:/pkg/llama-funasr-sensevoice.exe"));
        assert!(described.contains("--backend vulkan"));
        // 参数顺序要保持，否则看不出引擎实际收到的调用长什么样
        assert_eq!(
            described,
            "C:/pkg/llama-funasr-sensevoice.exe -m C:/pkg/models/sensevoice.gguf \
             -a C:/临时/录音.wav --srt --vad C:/pkg/models/fsmn-vad.gguf --backend vulkan"
        );
    }

    #[test]
    fn describe_command_without_arguments_is_just_the_program() {
        assert_eq!(
            describe_command(&Command::new("C:/pkg/engine.exe")),
            "C:/pkg/engine.exe"
        );
    }
}
