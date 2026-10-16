//! ASR 引擎自检探针：指定资源目录与音频，跑一次转写，打印实际选中的后端与设备。
//!
//! 用来验证「多引擎候选」这条链路，不用开界面：
//!
//! - 通用包（主引擎 CPU + `-vulkan.exe`）→ `auto` 应选中 Vulkan，并认出显卡型号
//! - CUDA 包（显卡架构不匹配时）→ `auto` 先试 CUDA 失败，最后落到 CPU
//!
//! 用法：`cargo run --example asr_probe -- <资源目录> <音频文件> [auto|cpu|vulkan|cuda]`
//!
//! 资源目录里应有 `llama-funasr-sensevoice.exe`（必需）与 `models/*.gguf`；
//! 通用包还会多一个 `llama-funasr-sensevoice-vulkan.exe`。音频要能被 FunASR 直接读（wav/mp3/flac）。

use robin_lib::asr::AsrRunner;
use robin_lib::config;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(dir), Some(audio)) = (args.next(), args.next()) else {
        eprintln!(
            "用法：cargo run --example asr_probe -- <资源目录> <音频文件> [auto|cpu|vulkan|cuda]"
        );
        std::process::exit(2);
    };
    let backend = args.next().unwrap_or_else(|| "auto".to_string());
    let dir = PathBuf::from(dir);

    // 让 asr::engine_candidates 在同一个目录里找附加引擎。
    config::set_resource_dir(dir.clone());
    let runner = AsrRunner {
        executable: dir.join("llama-funasr-sensevoice.exe"),
        backend: backend.clone(),
        model: dir.join("models/sensevoice-small-q8.gguf"),
        vad: dir.join("models/fsmn-vad.gguf"),
    };

    match runner.transcribe(&PathBuf::from(audio)) {
        Ok((transcript, run)) => {
            println!("请求后端：{backend}");
            println!("实际使用：{}", run.label());
            println!("转写耗时：{:.1} 秒", run.secs);
            println!(
                "分段 {} 条 / 时长 {:?} 秒",
                transcript.segments.len(),
                transcript.duration_secs
            );
            if let Some(first) = transcript.segments.first() {
                println!("首段：{}  {}", first.range, first.text);
            }
        }
        Err(error) => {
            println!("转写失败：{error:#}");
            std::process::exit(1);
        }
    }
}
