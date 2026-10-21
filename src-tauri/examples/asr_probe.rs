//! ASR 自检探针：指定资源目录与音频，跑一次转写，打印耗时与首段。
//!
//! 用来验证整条链路（VAD 切分 → 进程内解码），不用开界面：
//!
//! 用法：`cargo run --example asr_probe -- <资源目录> <音频文件>`
//!
//! 资源目录里应有 `llama-funasr-vad.exe` 与 `models/{sensevoice-int8.onnx,
//! sensevoice-tokens.txt,fsmn-vad.gguf}` —— 也就是 `npm run stage:asr` 之后
//! `src-tauri/` 下的布局（binaries 与 resources 合并后的样子）。

use robin_lib::asr::AsrRunner;
use robin_lib::config;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(dir), Some(audio)) = (args.next(), args.next()) else {
        eprintln!("用法：cargo run --example asr_probe -- <资源目录> <音频文件>");
        std::process::exit(2);
    };
    let dir = PathBuf::from(dir);
    config::set_resource_dir(dir.clone());

    // 第三个参数可以指定引擎（sensevoice / qwen3），默认 SenseVoice。
    let engine = robin_lib::asr::Engine::from_slug(
        &args.next().unwrap_or_else(|| "sensevoice".to_string()),
    );
    let runner = AsrRunner {
        vad_exe: dir.join("llama-funasr-vad.exe"),
        vad: dir.join("models/fsmn-vad.gguf"),
        model: dir.join("models/sensevoice-int8.onnx"),
        tokens: dir.join("models/sensevoice-tokens.txt"),
        engine,
        qwen3_dir: dir.join("models/qwen3"),
    };

    match runner.transcribe(&PathBuf::from(audio)) {
        Ok((transcript, run)) => {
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
            // 可选的第三个参数：把逐段结果写成 `起 -- 止: 文本`，
            // 方便和别的引擎逐段对比（不传就只打印摘要）。
            if let Some(out) = args.next() {
                let body: String = transcript
                    .segments
                    .iter()
                    .map(|s| format!("{}: {}\n", s.range, s.text))
                    .collect();
                std::fs::write(&out, body).expect("写转写结果失败");
                println!("已写入：{out}");
            }
        }
        Err(error) => {
            println!("转写失败：{error:#}");
            std::process::exit(1);
        }
    }
}
