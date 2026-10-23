//! ASR 自检探针：指定资源目录与音频，跑一次转写，打印耗时与首段。
//!
//! 用来验证整条链路（VAD 切分 → 进程内解码），不用开界面：
//!
//! 用法：`cargo run --example asr_probe -- <资源目录> <音频文件> [人数] [输出文件] [--sherpa]`
//!
//! 传第三个参数（人数）会额外跑一次说话人分离，用来验证模型与对齐。
//!
//! 资源目录里应有 `llama-funasr-vad.exe` 与 `models/{sensevoice-int8.onnx,
//! sensevoice-tokens.txt,fsmn-vad.gguf}` —— 也就是 `npm run stage:asr` 之后
//! `src-tauri/` 下的布局（binaries 与 resources 合并后的样子）。

use robin_lib::asr::AsrRunner;
use robin_lib::config;
use robin_lib::diarize;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(dir), Some(audio)) = (args.next(), args.next()) else {
        eprintln!("用法：cargo run --example asr_probe -- <资源目录> <音频文件>");
        std::process::exit(2);
    };
    let dir = PathBuf::from(dir);
    config::set_resource_dir(dir.clone());

    // 可选参数：纯数字 = 人数（跑说话人分离）；其它 = 输出文件路径。
    let mut speakers: Option<u32> = None;
    let mut out_path: Option<String> = None;
    let mut slow_diarize = false;
    for value in args {
        if value == "--sherpa" {
            slow_diarize = true;
            continue;
        }
        match value.parse::<u32>() {
            Ok(count) => speakers = Some(count),
            Err(_) => out_path = Some(value),
        }
    }
    let model_dir = dir.join("models");
    let runner = AsrRunner {
        vad_exe: dir.join("llama-funasr-vad.exe"),
        vad: model_dir.join("fsmn-vad.gguf"),
        model: model_dir.join("sensevoice-int8.onnx"),
        tokens: model_dir.join("sensevoice-tokens.txt"),
        // 探针只是一个对照工具，用默认的 4 线程即可。
        threads: 4,
        diarize: speakers.map(|speakers| diarize::Options {
            segmentation: model_dir.join("diarization-segmentation.int8.onnx"),
            embedding: model_dir.join("diarization-embedding.onnx"),
            speakers,
            fast: !slow_diarize,
            threads: 4,
        }),
        on_stage: None,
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
                match first.speaker {
                    Some(speaker) => println!(
                        "首段：{} · 说话人 {}  {}",
                        first.range, speaker, first.text
                    ),
                    None => println!("首段：{}  {}", first.range, first.text),
                }
            }
            // 可选的第三个参数：把逐段结果写成 `起 -- 止: 文本`，
            // 方便和别的引擎逐段对比（不传就只打印摘要）。
            if let Some(out) = out_path {
                let body: String = transcript
                    .segments
                    .iter()
                    .map(|s| match s.speaker {
                        Some(speaker) => format!("{} · 说话人 {}: {}\n", s.range, speaker, s.text),
                        None => format!("{}: {}\n", s.range, s.text),
                    })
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
