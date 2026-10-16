//! 离线混音：把麦克风与系统声音两路合成一条单声道音轨。
//!
//! 与 meetily 的差异（有意为之）：
//!
//! - **软限幅**：meetily 用 `sum / |sum|` 处理超幅，等于硬削波，会产生刺耳的
//!   谐波失真。这里用 C1 连续的分段指数曲线：小信号原样通过，大信号平滑压向
//!   ±1.0，永不削顶。
//! - **漂移校正**：两路声卡时钟不可能完全一致，录久了会逐渐错位。这里按两路
//!   各自的「总样本数 → 统一输出长度」设定重采样步长，把两路对齐到同一长度，
//!   误差被摊薄到整段，而不是集中在尾部。
//! - **抽取前低通**：采样率不同时（例如 44.1k 麦克风 + 48k 系统声）降采样会
//!   产生混叠，先用滑动平均低通再抽取。
//!
//! 文件级混音按块流式处理，内存占用与录音时长无关。

use anyhow::{anyhow, Context, Result};
use hound::{SampleFormat as WavFormat, WavReader, WavSpec, WavWriter};
use std::collections::VecDeque;
use std::path::Path;

/// 每次从 WAV 读取的帧数（约 10 秒 @48k）。
const IN_BLOCK_FRAMES: usize = 48_000 * 10;
/// 每次写出的输出样本数（约 1 秒 @48k）。
const OUT_BLOCK: usize = 48_000;

// ---------------------------------------------------------------------------
// 软限幅
// ---------------------------------------------------------------------------

/// 线性区阈值。|x| 不超过它时输出等于输入。
const LIMIT_THRESHOLD: f32 = 0.7;
/// 压缩区的渐近上限。刻意略低于 1.0，保证输出永远到不了满量程。
const LIMIT_CEILING: f32 = 0.999;
/// 两路时长差异在此比例内视为时钟漂移（拉伸校正）；超出则视为某一路提前结束。
const DRIFT_TOLERANCE: f64 = 0.02;

/// 软限幅：小信号保持线性，大信号平滑压向 ±0.999，永不削顶。
///
/// 两段拼接：`|x| <= T` 原样通过；超出部分用
/// `T + R·(1 - e^(-over/R))`（`R = CEILING - T`）逼近上限。该曲线在 `T` 处
/// 取值为 `T`、斜率为 1，与线性段一阶连续，因此不会像硬削波那样在拐点产生
/// 高次谐波。上限取 0.999 而非 1.0，是为了让输出永远够不到满量程。
pub fn soft_limit(x: f32) -> f32 {
    let magnitude = x.abs();
    if magnitude <= LIMIT_THRESHOLD {
        return x;
    }
    let range = LIMIT_CEILING - LIMIT_THRESHOLD;
    let over = magnitude - LIMIT_THRESHOLD;
    let limited = LIMIT_THRESHOLD + range * (1.0 - (-over / range).exp());
    limited * x.signum()
}

// ---------------------------------------------------------------------------
// 抽取前低通
// ---------------------------------------------------------------------------

/// 滑动平均低通。窗口跨块保留，可流式喂入。
struct MovingAverage {
    window: usize,
    sum: f64,
    buf: VecDeque<f32>,
}

impl MovingAverage {
    fn new(window: usize) -> Self {
        let window = window.max(1);
        Self {
            window,
            sum: 0.0,
            buf: VecDeque::with_capacity(window),
        }
    }

    /// 推入一个样本并返回滤波结果。启动阶段窗口未填满时按已有样本取均值。
    fn push(&mut self, sample: f32) -> f32 {
        self.buf.push_back(sample);
        self.sum += sample as f64;
        while self.buf.len() > self.window {
            if let Some(old) = self.buf.pop_front() {
                self.sum -= old as f64;
            }
        }
        (self.sum / self.buf.len() as f64) as f32
    }
}

// ---------------------------------------------------------------------------
// 线性插值重采样
// ---------------------------------------------------------------------------

/// 流式线性插值重采样器。位置与插值支点跨块保留，因此可以任意切块喂入。
pub struct Resampler {
    /// 每个输出样本消耗的输入样本数（输入率 / 输出率）。
    step: f64,
    /// 下一个输出样本在当前块内的位置（以输入样本为单位，可为 -1.0 引用上块末样本）。
    pos: f64,
    /// 上一块最后一个输入样本，供跨块插值。
    carry: Option<f32>,
    /// 抽取前低通；仅降采样时启用。
    lowpass: Option<MovingAverage>,
    /// 步长恰为 1 时直接透传，省掉一次拷贝与插值。
    passthrough: bool,
}

impl Resampler {
    /// 按「总输入样本数 → 总输出样本数」创建，用于消除两路时钟漂移。
    pub fn with_lengths(in_len: usize, out_len: usize) -> Self {
        let step = if out_len == 0 {
            1.0
        } else {
            in_len as f64 / out_len as f64
        };
        Self::with_step(step)
    }

    /// 按「每个输出样本消耗多少输入样本」创建。步长恰为 1 时直接透传。
    pub fn with_step(step: f64) -> Self {
        let passthrough = (step - 1.0).abs() < 1e-9;
        // 只有降采样才需要抗混叠低通；升采样不产生混叠。
        let lowpass = if step > 1.0 + 1e-9 {
            Some(MovingAverage::new(step.round() as usize))
        } else {
            None
        };
        Self {
            step,
            pos: 0.0,
            carry: None,
            lowpass,
            passthrough,
        }
    }

    /// 推入一块输入（-1.0 ~ 1.0），把重采样结果追加到 `out`。
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.passthrough {
            out.extend_from_slice(input);
            return;
        }

        // 需要低通时先滤波，滤波不改变长度。
        let filtered: Vec<f32> = match self.lowpass.as_mut() {
            Some(filter) => input.iter().map(|&x| filter.push(x)).collect(),
            None => input.to_vec(),
        };
        let block = filtered.as_slice();
        let len = block.len();

        // 需要 idx 与 idx+1 都在可用范围内，因此要求 idx < len - 1。
        let mut idx = self.pos;
        while idx < len as f64 - 1.0 {
            if let Some(sample) = sample_linear(block, self.carry, idx) {
                out.push(sample);
            }
            idx += self.step;
        }
        // 下一块把本块末样本当作虚拟的 -1 号位置。
        self.pos = idx - len as f64;
        self.carry = Some(block[len - 1]);
    }
}

/// 在 `idx` 处线性插值。`idx` 为 -1.0 时取 `carry`。
fn sample_linear(block: &[f32], carry: Option<f32>, idx: f64) -> Option<f32> {
    let base = idx.floor();
    let frac = (idx - base) as f32;
    let at = |k: i64| -> Option<f32> {
        if k < 0 {
            if k == -1 { carry } else { None }
        } else {
            block.get(k as usize).copied()
        }
    };
    let a = at(base as i64)?;
    if frac == 0.0 {
        return Some(a);
    }
    let b = at(base as i64 + 1)?;
    Some(a + (b - a) * frac)
}

// ---------------------------------------------------------------------------
// 纯函数混音（整段内存版，便于测试）
// ---------------------------------------------------------------------------

/// 把两路单声道 i16 混成一路。输出长度为两路中较长者。
pub fn mix_tracks(
    mic: &[i16],
    mic_rate: u32,
    system: &[i16],
    system_rate: u32,
    out_rate: u32,
) -> Vec<i16> {
    let target_secs = duration_secs(mic.len(), mic_rate).max(duration_secs(system.len(), system_rate));
    let out_len = (target_secs * out_rate.max(1) as f64).round() as usize;
    if out_len == 0 {
        return Vec::new();
    }
    let mic_step = track_step(mic.len(), mic_rate, out_rate, target_secs, out_len);
    let sys_step = track_step(system.len(), system_rate, out_rate, target_secs, out_len);

    let mic_out = resample_with_step(&to_f32(mic), mic_step, out_len);
    let sys_out = resample_with_step(&to_f32(system), sys_step, out_len);

    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        out.push(to_i16(soft_limit(mic_out[i] + sys_out[i])));
    }
    out
}

fn duration_secs(frames: usize, rate: u32) -> f64 {
    frames as f64 / rate.max(1) as f64
}

/// 计算一路的重采样步长。
///
/// 两路时长差异在 `DRIFT_TOLERANCE` 内时视为声卡时钟漂移，按「总样本数 → 统一
/// 输出长度」拉伸，把误差摊到整段；差异超出容差说明某一路提前结束（设备异常或
/// 系统声源静默），按标称速率重采样、尾部补静音，避免把短音轨硬拉长。
fn track_step(frames: usize, rate: u32, out_rate: u32, target_secs: f64, out_len: usize) -> f64 {
    if target_secs <= 0.0 || out_len == 0 {
        return 1.0;
    }
    let deviation = (duration_secs(frames, rate) - target_secs).abs() / target_secs;
    if deviation <= DRIFT_TOLERANCE {
        frames as f64 / out_len as f64
    } else {
        rate.max(1) as f64 / out_rate.max(1) as f64
    }
}

/// 按给定步长把一段浮点样本重采样到恰好 `out_len` 个样本（不足补零、超出截断）。
fn resample_with_step(input: &[f32], step: f64, out_len: usize) -> Vec<f32> {
    if out_len == 0 {
        return Vec::new();
    }
    if (step - 1.0).abs() < 1e-9 && input.len() == out_len {
        return input.to_vec();
    }
    let mut resampler = Resampler::with_step(step);
    let mut out = Vec::with_capacity(out_len);
    resampler.push(input, &mut out);
    // 浮点舍入可能少一两个样本，补齐后截断到精确长度。
    out.resize(out_len, 0.0);
    out.truncate(out_len);
    out
}

fn to_f32(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| s as f32 / i16::MAX as f32).collect()
}

fn to_i16(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
}

// ---------------------------------------------------------------------------
// 文件级流式混音
// ---------------------------------------------------------------------------

/// 混音两个 WAV 文件，写出单声道 16-bit WAV。
///
/// 按块流式处理，内存占用与录音时长无关；用两路总长度比校正时钟漂移。
pub fn mix_wav_files(mic: &Path, system: &Path, out: &Path, out_rate: u32) -> Result<()> {
    let mic_reader = WavReader::open(mic).with_context(|| format!("打开麦克风录音失败：{}", mic.display()))?;
    let sys_reader = WavReader::open(system).with_context(|| format!("打开系统声音录音失败：{}", system.display()))?;

    let mic_spec = mic_reader.spec();
    let sys_spec = sys_reader.spec();
    let mic_frames = mic_reader.duration() as usize;
    let sys_frames = sys_reader.duration() as usize;

    let target_secs = duration_secs(mic_frames, mic_spec.sample_rate)
        .max(duration_secs(sys_frames, sys_spec.sample_rate));
    let out_len = (target_secs * out_rate.max(1) as f64).round() as usize;

    let spec = WavSpec {
        channels: 1,
        sample_rate: out_rate,
        bits_per_sample: 16,
        sample_format: WavFormat::Int,
    };
    let mut writer = WavWriter::create(out, spec).with_context(|| format!("创建混音文件失败：{}", out.display()))?;

    let mic_step = track_step(mic_frames, mic_spec.sample_rate, out_rate, target_secs, out_len);
    let sys_step = track_step(sys_frames, sys_spec.sample_rate, out_rate, target_secs, out_len);
    let mut mic_resampler = Resampler::with_step(mic_step);
    let mut sys_resampler = Resampler::with_step(sys_step);

    let mut mic_iter = mic_reader.into_samples::<i16>();
    let mut sys_iter = sys_reader.into_samples::<i16>();

    let mic_channels = mic_spec.channels as usize;
    let sys_channels = sys_spec.channels as usize;

    let mut mic_buf: VecDeque<f32> = VecDeque::new();
    let mut sys_buf: VecDeque<f32> = VecDeque::new();
    let mut written = 0usize;

    loop {
        let mic_done = pump(&mut mic_iter, mic_channels, &mut mic_resampler, &mut mic_buf, OUT_BLOCK)?;
        let sys_done = pump(&mut sys_iter, sys_channels, &mut sys_resampler, &mut sys_buf, OUT_BLOCK)?;

        let available = mic_buf.len().max(sys_buf.len());
        if available == 0 {
            if mic_done && sys_done {
                break;
            }
            continue;
        }
        if written >= out_len {
            break;
        }
        let take = available.min(OUT_BLOCK).min(out_len - written);
        for _ in 0..take {
            let a = mic_buf.pop_front().unwrap_or(0.0);
            let b = sys_buf.pop_front().unwrap_or(0.0);
            writer
                .write_sample(to_i16(soft_limit(a + b)))
                .context("写入混音样本失败")?;
        }
        written += take;

        if mic_done && sys_done && mic_buf.is_empty() && sys_buf.is_empty() {
            break;
        }
    }

    // 若因漂移校正的输出长度与实际产出略有出入，用静音补齐。
    while written < out_len {
        writer.write_sample(0i16).context("补齐混音样本失败")?;
        written += 1;
    }

    writer.finalize().context("完成混音文件失败")?;
    Ok(())
}

/// 把一路 WAV 采样补齐到至少 `target` 个输出样本。返回 `true` 表示输入已耗尽。
fn pump(
    samples: &mut dyn Iterator<Item = Result<i16, hound::Error>>,
    channels: usize,
    resampler: &mut Resampler,
    out: &mut VecDeque<f32>,
    target: usize,
) -> Result<bool> {
    let channels = channels.max(1);
    while out.len() < target {
        let mut chunk: Vec<i16> = Vec::with_capacity(IN_BLOCK_FRAMES * channels);
        for _ in 0..IN_BLOCK_FRAMES * channels {
            match samples.next() {
                Some(Ok(sample)) => chunk.push(sample),
                Some(Err(error)) => return Err(anyhow!("读取 WAV 采样失败：{error}")),
                None => break,
            }
        }
        if chunk.is_empty() {
            return Ok(true);
        }
        let mono = frames_to_mono(&chunk, channels);
        let mut produced = Vec::new();
        resampler.push(&mono, &mut produced);
        out.extend(produced);
    }
    Ok(false)
}

/// 交错的多声道 i16 采样降为单声道浮点（各声道取平均）。
fn frames_to_mono(values: &[i16], channels: usize) -> Vec<f32> {
    values
        .chunks(channels)
        .map(|frame| {
            let sum: i32 = frame.iter().map(|&v| v as i32).sum();
            (sum as f32 / frame.len() as f32) / i16::MAX as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::WavWriter;
    use std::path::PathBuf;

    #[test]
    fn soft_limit_passes_small_signals_through() {
        assert!((soft_limit(0.3) - 0.3).abs() < 1e-6);
        assert!((soft_limit(-0.5) + 0.5).abs() < 1e-6);
        assert!((soft_limit(0.0)).abs() < 1e-6);
    }

    #[test]
    fn soft_limit_never_exceeds_one() {
        for raw in [1.0, 1.5, 3.0, 10.0, 100.0] {
            assert!(soft_limit(raw) < 1.0, "正向 {raw} 超出上限");
            assert!(soft_limit(-raw) > -1.0, "负向 {raw} 超出下限");
        }
    }

    #[test]
    fn soft_limit_is_monotonic_and_continuous() {
        let mut previous = soft_limit(0.0);
        let mut x = 0.0f32;
        while x < 4.0 {
            x += 0.001;
            let current = soft_limit(x);
            assert!(current >= previous - 1e-6, "在 {x} 处不单调");
            assert!(current - previous < 0.01, "在 {x} 处不连续");
            previous = current;
        }
    }

    #[test]
    fn soft_limit_is_symmetric() {
        for raw in [0.2f32, 0.8, 1.3, 5.0] {
            assert!((soft_limit(raw) + soft_limit(-raw)).abs() < 1e-6);
        }
    }

    #[test]
    fn mixing_same_rate_tracks_adds_samples() {
        let mic = vec![10_000i16; 4];
        let system = vec![5_000i16; 4];
        let out = mix_tracks(&mic, 48_000, &system, 48_000, 48_000);
        assert_eq!(out.len(), 4);
        for sample in out {
            assert!((sample as i32 - 15_000).abs() <= 1, "实际 {sample}");
        }
    }

    #[test]
    fn mixing_soft_limits_instead_of_clipping() {
        // 30000 + 30000 = 60000，硬削波会截到 32767；软限幅应落在 (30000, 32767) 之间。
        let mic = vec![30_000i16; 8];
        let system = vec![30_000i16; 8];
        let out = mix_tracks(&mic, 48_000, &system, 48_000, 48_000);
        for sample in out {
            assert!(sample > 30_000, "软限幅压得过狠：{sample}");
            assert!(sample < i16::MAX, "出现削顶：{sample}");
        }
    }

    #[test]
    fn mixing_one_silent_track_keeps_the_other() {
        let mic = vec![8_000i16; 4];
        let silent = vec![0i16; 4];
        let out = mix_tracks(&mic, 48_000, &silent, 48_000, 48_000);
        assert_eq!(out.len(), 4);
        for sample in out {
            assert!((sample as i32 - 8_000).abs() <= 1, "实际 {sample}");
        }
    }

    #[test]
    fn mixing_pads_the_shorter_track_with_silence() {
        // 麦克风 0.1 秒，系统声 0.05 秒 → 输出应保持 0.1 秒。
        let mic = vec![1_000i16; 100];
        let system = vec![1_000i16; 50];
        let out = mix_tracks(&mic, 1_000, &system, 1_000, 1_000);
        assert_eq!(out.len(), 100);
        // 前半段两路都有声音，后半段只剩麦克风。
        assert!(out[0] > 1_500, "前半段应叠加：{}", out[0]);
        assert!((out[90] as i32 - 1_000).abs() <= 2, "尾部应只剩麦克风：{}", out[90]);
    }

    #[test]
    fn resampler_passthrough_keeps_length_and_values() {
        let input: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
        let mut resampler = Resampler::with_lengths(100, 100);
        let mut out = Vec::new();
        resampler.push(&input, &mut out);
        assert_eq!(out.len(), 100);
        assert_eq!(out, input);
    }

    #[test]
    fn resampler_decimates_to_about_half() {
        let input: Vec<f32> = (0..1_000).map(|i| (i as f32 * 0.01).sin()).collect();
        let mut resampler = Resampler::with_lengths(1_000, 500);
        let mut out = Vec::new();
        resampler.push(&input, &mut out);
        assert!((out.len() as i32 - 500).abs() <= 1, "实际 {}", out.len());
    }

    #[test]
    fn resampler_is_consistent_across_block_boundaries() {
        let input: Vec<f32> = (0..997).map(|i| ((i as f32) * 0.017).sin()).collect();

        let mut whole = Vec::new();
        Resampler::with_lengths(input.len(), 613).push(&input, &mut whole);

        let mut split = Vec::new();
        let mut resampler = Resampler::with_lengths(input.len(), 613);
        for chunk in input.chunks(97) {
            resampler.push(chunk, &mut split);
        }

        assert_eq!(whole.len(), split.len(), "分块与整段输出长度不一致");
        for (a, b) in whole.iter().zip(split.iter()) {
            assert!((a - b).abs() < 1e-6, "分块与整段结果不一致");
        }
    }

    #[test]
    fn resample_with_step_returns_exact_length() {
        let input: Vec<f32> = (0..4_800).map(|i| (i as f32 * 0.01).sin()).collect();
        for len in [4_800usize, 4_410, 1_000, 7_777] {
            let step = input.len() as f64 / len as f64;
            let out = resample_with_step(&input, step, len);
            assert_eq!(out.len(), len);
        }
    }

    /// 用临时文件写入一段单声道 i16 WAV。
    fn write_wav(path: &PathBuf, samples: &[i16], rate: u32) {
        let spec = WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: WavFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec).unwrap();
        for &sample in samples {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn mix_wav_files_combines_both_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.wav");
        let system = dir.path().join("system.wav");
        let out = dir.path().join("recording.wav");

        write_wav(&mic, &vec![10_000i16; 4_800], 48_000);
        write_wav(&system, &vec![5_000i16; 4_800], 48_000);

        mix_wav_files(&mic, &system, &out, 48_000).unwrap();

        let mut reader = WavReader::open(&out).unwrap();
        assert_eq!(reader.spec().channels, 1);
        assert_eq!(reader.spec().sample_rate, 48_000);
        let samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(samples.len(), 4_800);
        for sample in samples {
            assert!((sample as i32 - 15_000).abs() <= 1, "实际 {sample}");
        }
    }

    #[test]
    fn mix_wav_files_aligns_different_sample_rates() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.wav");
        let system = dir.path().join("system.wav");
        let out = dir.path().join("recording.wav");

        // 两路都是 0.1 秒，但采样率不同。
        write_wav(&mic, &vec![10_000i16; 4_800], 48_000);
        write_wav(&system, &vec![5_000i16; 4_410], 44_100);

        mix_wav_files(&mic, &system, &out, 48_000).unwrap();

        let mut reader = WavReader::open(&out).unwrap();
        assert_eq!(reader.spec().sample_rate, 48_000);
        let samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
        // 输出长度应约为 0.1 秒 @48k。
        assert!((samples.len() as i32 - 4_800).abs() <= 2, "实际 {}", samples.len());
        // 两路都有声音，混音结果应明显大于单路。
        assert!(samples[2_000] > 10_000, "实际 {}", samples[2_000]);
    }

    #[test]
    fn mix_wav_files_handles_shorter_system_track() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.wav");
        let system = dir.path().join("system.wav");
        let out = dir.path().join("recording.wav");

        write_wav(&mic, &vec![8_000i16; 9_600], 48_000);
        write_wav(&system, &vec![8_000i16; 4_800], 48_000);

        mix_wav_files(&mic, &system, &out, 48_000).unwrap();

        let mut reader = WavReader::open(&out).unwrap();
        let samples: Vec<i16> = reader.samples::<i16>().map(|s| s.unwrap()).collect();
        assert!((samples.len() as i32 - 9_600).abs() <= 2, "实际 {}", samples.len());
        // 前半段两路叠加，后半段只剩麦克风。
        assert!(samples[1_000] > 14_000, "前半段应叠加：{}", samples[1_000]);
        assert!((samples[8_000] as i32 - 8_000).abs() <= 2, "尾部应只剩麦克风：{}", samples[8_000]);
    }
}
