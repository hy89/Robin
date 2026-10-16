//! 录音链路自检：不依赖界面，直接录一段并校验产物。
//!
//! ```bash
//! cd src-tauri
//! # 只录麦克风
//! cargo run --example record_probe -- 5
//! # 麦克风 + 系统声音（loopback），并校验录到了 440Hz 测试音
//! cargo run --example record_probe -- 6 --system --expect-tone 440
//! ```
//!
//! 会真实打开音频设备，录 `N` 秒（中途暂停一段），然后：
//! 校验 WAV 能否被解析、声道/位深是否符合预期、时长是否等于「总时长 - 暂停时长」；
//! 若指定 `--expect-tone`，还会用 Goertzel 算法确认该频率确实出现在录音里
//! ——这是「系统声音真的混进来了」的硬证据。

use anyhow::{Context, Result};
use chrono::Local;
use cpal::traits::{DeviceTrait, HostTrait};
use robin_lib::recorder::{Recorder, RecordingOptions};
use robin_lib::session::SessionPaths;
use std::time::Duration;

struct Args {
    seconds: u64,
    capture_system: bool,
    mic: Option<String>,
    speaker: Option<String>,
    expect_tone: Option<f32>,
    pause: bool,
}

fn parse_args() -> Args {
    let mut args = Args {
        seconds: 5,
        capture_system: false,
        mic: None,
        speaker: None,
        expect_tone: None,
        pause: true,
    };
    let mut positional = true;
    let mut items = std::env::args().skip(1);
    while let Some(item) = items.next() {
        match item.as_str() {
            "--system" => args.capture_system = true,
            "--no-pause" => args.pause = false,
            "--mic" => args.mic = items.next(),
            "--speaker" => args.speaker = items.next(),
            "--expect-tone" => {
                args.expect_tone = items.next().and_then(|value| value.parse().ok());
            }
            other if positional => {
                if let Ok(value) = other.parse() {
                    args.seconds = value;
                }
                positional = false;
            }
            _ => {}
        }
    }
    args
}

/// 列出输入/输出设备，便于确认 cpal 实际选中的是哪一个。
fn list_devices() {
    let host = cpal::default_host();

    println!("输入设备（麦克风）：");
    match host.input_devices() {
        Ok(devices) => {
            for (index, device) in devices.enumerate() {
                let name = device.name().unwrap_or_else(|_| "<未知>".into());
                let config = match device.default_input_config() {
                    Ok(config) => format!(
                        "{:?} / {} Hz / {} 声道",
                        config.sample_format(),
                        config.sample_rate().0,
                        config.channels()
                    ),
                    Err(error) => format!("<读取配置失败: {error}>"),
                };
                println!("  [{index}] {name}  → {config}");
            }
        }
        Err(error) => println!("  <枚举失败: {error}>"),
    }
    match host.default_input_device() {
        Some(device) => println!(
            "  默认：{}",
            device.name().unwrap_or_else(|_| "<未知>".into())
        ),
        None => println!("  默认：<无>"),
    }

    println!("输出设备（扬声器，loopback 用）：");
    match host.output_devices() {
        Ok(devices) => {
            for (index, device) in devices.enumerate() {
                let name = device.name().unwrap_or_else(|_| "<未知>".into());
                let config = match device.default_output_config() {
                    Ok(config) => format!(
                        "{:?} / {} Hz / {} 声道",
                        config.sample_format(),
                        config.sample_rate().0,
                        config.channels()
                    ),
                    Err(error) => format!("<读取配置失败: {error}>"),
                };
                println!("  [{index}] {name}  → {config}");
            }
        }
        Err(error) => println!("  <枚举失败: {error}>"),
    }
    match host.default_output_device() {
        Some(device) => println!(
            "  默认：{}",
            device.name().unwrap_or_else(|_| "<未知>".into())
        ),
        None => println!("  默认：<无>"),
    }
    println!();
}

/// 用 Goertzel 算法估算单个频点的幅值（无需 FFT 依赖）。
fn goertzel(samples: &[f32], sample_rate: u32, freq: f32) -> f32 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let k = ((n as f32 * freq) / sample_rate as f32).round();
    let omega = 2.0 * std::f32::consts::PI * k / n as f32;
    let coeff = 2.0 * omega.cos();
    let (mut s1, mut s2) = (0.0f32, 0.0f32);
    for &sample in samples {
        let s0 = sample + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
    power.sqrt() * 2.0 / n as f32
}

fn main() -> Result<()> {
    let args = parse_args();
    list_devices();

    let root = std::env::temp_dir().join("robin-record-probe");
    std::fs::create_dir_all(&root).context("创建探针目录失败")?;
    let session = SessionPaths::create(&root, Local::now())?;

    let options = RecordingOptions {
        mic_device: args.mic.clone(),
        system_device: args.speaker.clone(),
        capture_system: args.capture_system,
    };

    let recorder = Recorder::new();
    recorder.start(session.clone(), options)?;

    // 暂停区间按总时长的 1/3 ~ 2/3 取，保证任何 N 都会真正经过一次暂停与恢复。
    let seconds = args.seconds;
    let pause_at = if args.pause { (seconds / 3).max(1) } else { u64::MAX };
    let resume_at = if args.pause {
        (seconds * 2 / 3).max(pause_at + 1).min(seconds)
    } else {
        u64::MAX
    };
    let paused_secs = if args.pause { resume_at - pause_at } else { 0 };
    println!(
        "开始录音，共 {seconds} 秒（{}），系统声音：{}",
        if args.pause {
            format!("第 {pause_at}~{resume_at} 秒之间暂停，共 {paused_secs} 秒")
        } else {
            "不暂停".to_string()
        },
        if args.capture_system { "开" } else { "关" }
    );

    for elapsed in 1..=seconds {
        std::thread::sleep(Duration::from_secs(1));
        let snapshot = recorder.snapshot();
        if snapshot.capturing_system {
            println!(
                "  t={elapsed}s  麦克风时长={:.2}s rms={:.4}  系统声时长={:.2}s rms={:.4} peak={:.4}",
                snapshot.duration_secs,
                snapshot.mic_rms,
                snapshot.system_duration_secs,
                snapshot.system_rms,
                snapshot.system_peak
            );
        } else {
            println!(
                "  t={elapsed}s  有效时长={:.2}s  rms={:.4}  peak={:.4}",
                snapshot.duration_secs, snapshot.mic_rms, snapshot.mic_peak
            );
        }
        if elapsed == pause_at {
            recorder.pause()?;
            println!("  → 已暂停");
        }
        if elapsed == resume_at {
            recorder.resume()?;
            println!("  → 已继续");
        }
    }

    let stopped = recorder.stop()?;
    let path = stopped.recording.clone();
    println!("\n录音结束：{}", path.display());

    let mut reader = hound::WavReader::open(&path).context("打开录音文件失败")?;
    let spec = reader.spec();
    let samples: Vec<f32> = reader
        .samples::<i16>()
        .map(|s| s.unwrap_or(0) as f32 / i16::MAX as f32)
        .collect();
    let duration = samples.len() as f64 / spec.sample_rate as f64;
    let peak = samples.iter().fold(0f32, |acc, s| acc.max(s.abs()));
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt();

    println!(
        "WAV 规格：{} Hz / {} 声道 / {} bit / {} 采样",
        spec.sample_rate,
        spec.channels,
        spec.bits_per_sample,
        samples.len()
    );
    println!("文件时长：{duration:.2}s  rms={rms:.4}  peak={peak:.4}");

    let expected = (seconds - paused_secs) as f64;
    let drift = (duration - expected).abs();
    println!("预期时长：{expected:.2}s（{seconds}s - {paused_secs}s 暂停），偏差 {drift:.2}s");

    assert_eq!(spec.channels, 1, "应为单声道");
    assert_eq!(spec.bits_per_sample, 16, "应为 16 bit");
    assert!(drift < 0.5, "暂停计时偏差过大：{drift:.2}s");

    if let Some(tone) = args.expect_tone {
        // 取录音中段 1 秒做频域检查，避开起止的淡入淡出。
        let window = spec.sample_rate as usize;
        let start = samples.len().saturating_sub(window) / 2;
        let slice = &samples[start..(start + window).min(samples.len())];
        let signal = goertzel(slice, spec.sample_rate, tone);
        let control = goertzel(slice, spec.sample_rate, tone * 5.0);
        println!("\n频域检查：{tone:.0}Hz 幅值={signal:.5}  对照 {:.0}Hz 幅值={control:.5}", tone * 5.0);
        assert!(
            signal > control * 8.0 && signal > 0.005,
            "录音里没有明显出现 {tone:.0}Hz 测试音（{signal:.5} vs 对照 {control:.5}）"
        );
        println!("✅ 确认录音中包含 {tone:.0}Hz 测试音 —— 系统声音已成功混入");
    }

    println!("\n✅ 录音链路自检通过");
    Ok(())
}
