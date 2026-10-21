//! Qwen3-ASR 模型下载。
//!
//! 模型不进安装包（983 MB），用户第一次选「准确」模式时才下。设计上的几个取舍：
//!
//! - **装到安装目录** `<安装目录>/models/qwen3/`。卸载时 NSIS 只做非递归 `RMDir`
//!   （目录空了才删），这个子目录里还有文件，所以会保留 —— 重装不用重下。
//! - **断点续传**：按文件用 `Range: bytes=N-` 接着下。1 GB 断一次重来太伤，
//!   而且下载慢的时候用户很可能中途退出。
//! - **只校验大小**：拉完的文件字节数必须与清单一致。不做哈希 —— 1 GB 算一遍
//!   要好几秒，而大小不对已经足够说明文件坏了。
//! - **两个源**：先连 huggingface.co，连不上或中途断了就换 hf-mirror.com 重试同一个文件。

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Runtime};

use crate::config;

/// 模型仓库（HuggingFace）。镜像把域名换掉即可。
const REPO: &str = "csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25";
const MIRRORS: [&str; 2] = ["https://huggingface.co", "https://hf-mirror.com"];

/// 需要下载的文件：仓库内路径 + 期望字节数。
const FILES: [(&str, u64); 6] = [
    ("conv_frontend.onnx", 44_148_281),
    ("encoder.int8.onnx", 182_491_662),
    ("decoder.int8.onnx", 755_914_231),
    ("tokenizer/merges.txt", 1_671_853),
    ("tokenizer/vocab.json", 2_776_833),
    ("tokenizer/tokenizer_config.json", 12_487),
];

/// 全部文件合计字节数，界面显示用。
pub fn total_bytes() -> u64 {
    FILES.iter().map(|(_, size)| size).sum()
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// 六个文件都在且大小正确。
    pub installed: bool,
    /// 当前已落盘的字节数（用于显示进度条）。
    pub bytes: u64,
    pub total: u64,
    pub dir: String,
}

/// 查当前状态。不联网，只看磁盘。
pub fn status() -> Status {
    let dir = config::qwen3_dir();
    let mut bytes = 0;
    let mut complete = true;
    for (name, size) in FILES {
        let path = dir.join(name);
        let actual = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        // 续传中的文件可能比期望值大（旧文件残留），也算字节数但不算完成。
        bytes += actual.min(size);
        if actual != size {
            complete = false;
        }
    }
    Status {
        installed: complete,
        bytes,
        total: total_bytes(),
        dir: dir.display().to_string(),
    }
}

#[derive(Clone, Serialize)]
struct Progress {
    downloaded: u64,
    total: u64,
    /// 当前文件名，界面可以显示「正在下载 encoder.int8.onnx」。
    file: String,
}

/// 下载缺失的文件。已经完整的文件会跳过，所以中断后再点一次是续传。
pub async fn ensure<R: Runtime>(app: &AppHandle<R>) -> Result<()> {
    let dir = config::qwen3_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("创建模型目录失败：{}", dir.display()))?;

    let total = total_bytes();
    // 已经下完的文件先计入进度，否则续传时进度条会从 0 开始跳。
    let mut done: u64 = FILES
        .iter()
        .map(|(name, size)| {
            let path = dir.join(name);
            match std::fs::metadata(&path) {
                Ok(meta) if meta.len() == *size => *size,
                Ok(meta) => meta.len().min(*size),
                Err(_) => 0,
            }
        })
        .sum();

    for (name, size) in FILES {
        let path = dir.join(name);
        let existing = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if existing == size {
            continue;
        }
        if existing > size {
            // 比期望值还大，说明是坏文件（或者换了版本），删了重下。
            std::fs::remove_file(&path).ok();
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        let base = done.saturating_sub(existing);
        download_one(app, name, size, &path, &mut done, base, total).await?;
    }

    let _ = app.emit("qwen3-download-done", total);
    Ok(())
}

/// 单个文件的下载（带续传与换源）。
async fn download_one<R: Runtime>(
    app: &AppHandle<R>,
    name: &str,
    size: u64,
    path: &Path,
    done: &mut u64,
    base: u64,
    total: u64,
) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .context("创建 HTTP 客户端失败")?;

    let mut last_error = String::new();
    for mirror in MIRRORS {
        let url = format!("{mirror}/{REPO}/resolve/main/{name}");
        match try_download(&client, &url, size, path, app, name, base, total, done).await {
            Ok(()) => return Ok(()),
            Err(error) => {
                crate::logging::warn(format!("从 {mirror} 下载 {name} 失败：{error:#}"));
                last_error = format!("{error:#}");
                // 换源前把这一轮追加的字节数退回去，避免进度条虚高。
                *done = base;
            }
        }
    }
    bail!("下载 {name} 失败（两个源都不可用）：{last_error}")
}

#[allow(clippy::too_many_arguments)]
async fn try_download<R: Runtime>(
    client: &reqwest::Client,
    url: &str,
    size: u64,
    path: &Path,
    app: &AppHandle<R>,
    name: &str,
    base: u64,
    total: u64,
    done: &mut u64,
) -> Result<()> {
    let resume_from = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut request = client.get(url);
    if resume_from > 0 && resume_from < size {
        request = request.header("Range", format!("bytes={resume_from}-"));
    }
    let response = request.send().await.context("请求失败")?;

    // 206 = 服务端接受了 Range；其它状态码都当作「从头下」。
    let append = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    if !response.status().is_success() {
        bail!("HTTP {}", response.status());
    }

    use std::io::Write;
    let mut file = if append {
        std::fs::OpenOptions::new().append(true).open(path)?
    } else {
        std::fs::File::create(path)?
    };
    *done = base + if append { resume_from } else { 0 };

    let mut response = response;
    let mut last_emit = 0u64;
    while let Some(chunk) = response.chunk().await.context("读取响应失败")? {
        file.write_all(&chunk)?;
        *done += chunk.len() as u64;
        // 每 4 MB 报一次，避免事件把界面刷爆。
        if *done - last_emit >= 4 * 1024 * 1024 {
            last_emit = *done;
            let _ = app.emit(
                "qwen3-progress",
                Progress {
                    downloaded: *done,
                    total,
                    file: name.to_string(),
                },
            );
        }
    }
    file.flush()?;

    let written = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    if written != size {
        bail!("文件大小不符：期望 {size}，实际 {written}");
    }
    let _ = app.emit(
        "qwen3-progress",
        Progress {
            downloaded: *done,
            total,
            file: name.to_string(),
        },
    );
    Ok(())
}

/// 删除已下载的模型（设置页「删除模型」）。
pub fn delete() -> Result<()> {
    let dir = config::qwen3_dir();
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("删除模型目录失败：{}", dir.display()))?;
    }
    Ok(())
}

/// 模型目录，供界面显示路径。
pub fn dir() -> PathBuf {
    config::qwen3_dir()
}
