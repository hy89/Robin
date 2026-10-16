//! 录音：麦克风（+ 可选系统声音）→ 单声道 i16 → 增量写 WAV。
//!
//! 设计要点（对比 meetily 与前一版实现的做法）：
//!
//! - **增量落盘**：采集回调把数据经 channel 交给 writer 线程，边录边写。
//!   旧实现在内存里堆 `Vec<i16>`，1 小时 48kHz 单声道要占几百 MB。
//! - **不改采样率**：按设备原生采样率写盘，重采样交给 FunASR 自带的 miniaudio
//!   （已实测支持任意采样率），避免引入 resampler 依赖与二次重采样损失。
//! - **不跑 VAD**：FunASR 自带 FSMN-VAD，不需要第二套模型运行时。
//! - **采集跑在专属线程**：`cpal::Stream` 不跨线程移动，避免平台 Send 限制。
//! - **两路各自落盘、停止时离线混音**：麦克风写 `microphone.wav`，系统声写
//!   `system.wav`，停止后再合成 `recording.wav`（见 [`crate::mix`]）。比实时混音
//!   简单得多，也不受两路回调节奏不一致的影响。
//!
//! 系统声音走 WASAPI loopback：cpal 在「用输出设备建输入流」时会自动打开
//! `AUDCLNT_STREAMFLAGS_LOOPBACK`，因此系统声采集只是把 `build_input_stream`
//! 的目标换成扬声器设备，并改用 `default_output_config()` 取格式
//! （输出设备的 `default_input_config()` 会直接报 `StreamTypeNotSupported`）。

use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, SupportedStreamConfig};
use hound::{SampleFormat as WavFormat, WavReader, WavSpec, WavWriter};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::mix;
use crate::session::SessionPaths;

/// 等待采集设备就绪的超时时间。
const READY_TIMEOUT: Duration = Duration::from_secs(10);

/// 系统声轨允许落后麦克风的时长（毫秒）。
///
/// WASAPI loopback 在「没有任何音频在渲染」时**完全不投递数据**（不是投递静音），
/// 所以系统轨会短于麦克风轨并导致时间轴错位。麦克风是连续投递的，用它当时间基准
/// 给系统轨补静音即可。余量用来区分「真实空档」与「设备缓冲抖动」：正常抖动在
/// 0.1 秒量级，留 0.3 秒足够。
const SYSTEM_PAD_MARGIN_MS: u64 = 300;

/// 录音状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecorderState {
    Idle,
    Recording,
    Paused,
}

/// 供界面轮询的状态快照。
#[derive(Debug, Clone, Copy, Serialize)]
pub struct RecordingSnapshot {
    pub state: RecorderState,
    /// 麦克风最近一次采集块的均方根（0.0 ~ 1.0）。保留旧字段名以兼容现有界面。
    pub rms: f32,
    /// 麦克风最近一次采集块的峰值（0.0 ~ 1.0）。
    pub peak: f32,
    pub mic_rms: f32,
    pub mic_peak: f32,
    /// 未采集系统声音时恒为 0。
    pub system_rms: f32,
    pub system_peak: f32,
    /// 是否正在采集系统声音。
    pub capturing_system: bool,
    /// 有效录音时长（秒）。暂停期间不增长。
    pub duration_secs: f64,
    /// 系统声音已落盘的时长（秒）。用于发现 loopback 落后于麦克风的情况。
    pub system_duration_secs: f64,
}

impl RecordingSnapshot {
    fn idle() -> Self {
        Self {
            state: RecorderState::Idle,
            rms: 0.0,
            peak: 0.0,
            mic_rms: 0.0,
            mic_peak: 0.0,
            system_rms: 0.0,
            system_peak: 0.0,
            capturing_system: false,
            duration_secs: 0.0,
            system_duration_secs: 0.0,
        }
    }
}

/// 一个可选的音频设备。
#[derive(Debug, Clone, Serialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

/// 界面用的设备清单。
#[derive(Debug, Clone, Serialize)]
pub struct AudioDeviceList {
    /// 麦克风等输入设备。
    pub inputs: Vec<AudioDeviceInfo>,
    /// 扬声器等输出设备（loopback 录制系统声音时选择）。
    pub outputs: Vec<AudioDeviceInfo>,
}

/// 开始录音的参数。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingOptions {
    /// 麦克风设备名；`None` 用系统默认设备。
    #[serde(default)]
    pub mic_device: Option<String>,
    /// 扬声器设备名；`None` 用系统默认设备。
    #[serde(default)]
    pub system_device: Option<String>,
    /// 是否同时采集系统声音。
    #[serde(default)]
    pub capture_system: bool,
}

/// 采集目标：普通输入设备，或输出设备的 loopback。
enum CaptureTarget {
    Input(Option<String>),
    Loopback(Option<String>),
}

/// 采集回调与 writer 线程共享的统计量。
struct Stats {
    /// 已写入文件的采样数。时长以它为准，因此暂停期间不增长。
    written_samples: AtomicU64,
    /// RMS / 峰值的 f32 位表示。
    rms: AtomicU32,
    peak: AtomicU32,
    paused: AtomicBool,
}

impl Stats {
    fn new() -> Self {
        Self {
            written_samples: AtomicU64::new(0),
            rms: AtomicU32::new(0),
            peak: AtomicU32::new(0),
            paused: AtomicBool::new(false),
        }
    }

    fn levels(&self) -> (f32, f32) {
        (
            f32::from_bits(self.rms.load(Ordering::Relaxed)),
            f32::from_bits(self.peak.load(Ordering::Relaxed)),
        )
    }

    fn duration_secs(&self, sample_rate: u32) -> f64 {
        self.written_samples.load(Ordering::Relaxed) as f64 / sample_rate.max(1) as f64
    }
}

struct Active {
    /// 每路采集线程一个停止信号。
    stop_txs: Vec<Sender<()>>,
    threads: Vec<JoinHandle<Result<()>>>,
    mic_stats: Arc<Stats>,
    system_stats: Option<Arc<Stats>>,
    mic_rate: u32,
    system_rate: u32,
    session: SessionPaths,
    capture_system: bool,
}

/// 录音器。内部持有当前会话，线程安全。
#[derive(Default)]
pub struct Recorder {
    inner: Mutex<Option<Active>>,
}

impl Recorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// 开始录音。
    ///
    /// 未开启系统声音时麦克风直接写入 `session.recording`；开启时麦克风与系统声
    /// 分别写入 `session.microphone` / `session.system`，等 [`Recorder::stop`] 时
    /// 再混音成 `session.recording`。
    pub fn start(&self, session: SessionPaths, options: RecordingOptions) -> Result<()> {
        let mut guard = self.inner.lock().map_err(|_| anyhow!("录音器状态损坏"))?;
        if guard.is_some() {
            return Err(anyhow!("已经在录音中"));
        }

        if let Some(parent) = session.recording.parent() {
            std::fs::create_dir_all(parent).context("创建会议目录失败")?;
        }

        let mut stop_txs: Vec<Sender<()>> = Vec::new();
        let mut threads: Vec<JoinHandle<Result<()>>> = Vec::new();
        let mut readies: Vec<Receiver<Result<u32, String>>> = Vec::new();

        // 麦克风：开启系统声时写中间文件，否则直接写最终文件。
        let mic_stats = Arc::new(Stats::new());
        let mic_path = if options.capture_system {
            session.microphone.clone()
        } else {
            session.recording.clone()
        };
        {
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
            let stats = Arc::clone(&mic_stats);
            let target = CaptureTarget::Input(options.mic_device.clone());
            threads.push(
                std::thread::Builder::new()
                    .name("robin-mic".into())
                    .spawn(move || capture_thread(target, stop_rx, mic_path, stats, ready_tx, None))
                    .context("启动麦克风采集线程失败")?,
            );
            stop_txs.push(stop_tx);
            readies.push(ready_rx);
        }

        // 系统声音（可选）。以麦克风的已写样本数当时间基准，用来补静音对齐。
        let mut system_stats = None;
        if options.capture_system {
            let stats = Arc::new(Stats::new());
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
            let thread_stats = Arc::clone(&stats);
            let reference = Arc::clone(&mic_stats);
            let path = session.system.clone();
            let target = CaptureTarget::Loopback(options.system_device.clone());
            threads.push(
                std::thread::Builder::new()
                    .name("robin-system".into())
                    .spawn(move || {
                        capture_thread(target, stop_rx, path, thread_stats, ready_tx, Some(reference))
                    })
                    .context("启动系统声音采集线程失败")?,
            );
            stop_txs.push(stop_tx);
            readies.push(ready_rx);
            system_stats = Some(stats);
        }

        // 等待所有采集设备就绪，把初始化错误同步回调用方。
        let mut rates = Vec::with_capacity(readies.len());
        for ready_rx in &readies {
            match ready_rx.recv_timeout(READY_TIMEOUT) {
                Ok(Ok(rate)) => rates.push(rate),
                Ok(Err(message)) => {
                    abort(stop_txs, threads);
                    return Err(anyhow!(message));
                }
                Err(_) => {
                    abort(stop_txs, threads);
                    return Err(anyhow!("启动录音超时，请检查音频设备是否被其他程序占用"));
                }
            }
        }

        let mic_rate = rates.first().copied().unwrap_or(48_000);
        let system_rate = rates.get(1).copied().unwrap_or(0);

        *guard = Some(Active {
            stop_txs,
            threads,
            mic_stats,
            system_stats,
            mic_rate,
            system_rate,
            session,
            capture_system: options.capture_system,
        });
        Ok(())
    }

    /// 停止录音并收尾（flush + 写 WAV 头）。返回本次会话路径。
    ///
    /// 若采集了系统声音，这里会完成离线混音并删除两个中间文件。
    pub fn stop(&self) -> Result<SessionPaths> {
        let active = self
            .inner
            .lock()
            .map_err(|_| anyhow!("录音器状态损坏"))?
            .take();
        let Some(active) = active else {
            return Err(anyhow!("当前没有在录音"));
        };

        let Active {
            stop_txs,
            threads,
            session,
            capture_system,
            mic_rate,
            system_rate,
            ..
        } = active;

        for stop_tx in &stop_txs {
            let _ = stop_tx.send(());
        }
        let mut first_error: Option<anyhow::Error> = None;
        for thread in threads {
            let outcome = match thread.join() {
                Ok(inner) => inner,
                Err(_) => Err(anyhow!("录音线程异常退出")),
            };
            if let Err(error) = outcome {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error.context("保存录音失败"));
        }

        if capture_system {
            // 两路设备在停止时冲刷的缓冲量不同，会让轨长差几十到几百毫秒。
            // 先补平长度，混音时就不需要做任何时间伸缩。
            align_track_lengths(&session.microphone, &session.system)?;
            // 以两路中较高的采样率作为输出，避免把主音轨降采样。
            let out_rate = mic_rate.max(system_rate).max(1);
            mix::mix_wav_files(&session.microphone, &session.system, &session.recording, out_rate)
                .context("混音失败")?;
            let _ = std::fs::remove_file(&session.microphone);
            let _ = std::fs::remove_file(&session.system);
        }
        Ok(session)
    }

    pub fn pause(&self) -> Result<()> {
        self.set_paused(true)
    }

    pub fn resume(&self) -> Result<()> {
        self.set_paused(false)
    }

    fn set_paused(&self, paused: bool) -> Result<()> {
        let guard = self.inner.lock().map_err(|_| anyhow!("录音器状态损坏"))?;
        let active = guard.as_ref().ok_or_else(|| anyhow!("当前没有在录音"))?;
        active.mic_stats.paused.store(paused, Ordering::Relaxed);
        if let Some(stats) = &active.system_stats {
            stats.paused.store(paused, Ordering::Relaxed);
        }
        Ok(())
    }

    /// 当前状态快照；未录音时返回 Idle。
    pub fn snapshot(&self) -> RecordingSnapshot {
        let Ok(guard) = self.inner.lock() else {
            return RecordingSnapshot::idle();
        };
        let Some(active) = guard.as_ref() else {
            return RecordingSnapshot::idle();
        };

        let paused = active.mic_stats.paused.load(Ordering::Relaxed);
        let (mic_rms, mic_peak) = active.mic_stats.levels();
        let (system_rms, system_peak) = active
            .system_stats
            .as_ref()
            .map(|stats| stats.levels())
            .unwrap_or((0.0, 0.0));

        RecordingSnapshot {
            state: if paused {
                RecorderState::Paused
            } else {
                RecorderState::Recording
            },
            rms: mic_rms,
            peak: mic_peak,
            mic_rms,
            mic_peak,
            system_rms,
            system_peak,
            capturing_system: active.system_stats.is_some(),
            duration_secs: active.mic_stats.duration_secs(active.mic_rate),
            system_duration_secs: active
                .system_stats
                .as_ref()
                .map(|stats| stats.duration_secs(active.system_rate))
                .unwrap_or(0.0),
        }
    }
}

/// 启动失败时收尾：通知所有采集线程并等它们退出。
fn abort(stop_txs: Vec<Sender<()>>, threads: Vec<JoinHandle<Result<()>>>) {
    for stop_tx in &stop_txs {
        let _ = stop_tx.send(());
    }
    for thread in threads {
        let _ = thread.join();
    }
}

/// 把较短的一路尾部补静音，使两个录音文件等长。
fn align_track_lengths(a: &Path, b: &Path) -> Result<()> {
    let a_frames = track_frames(a)?;
    let b_frames = track_frames(b)?;
    if a_frames == b_frames {
        return Ok(());
    }
    let (path, have, target) = if a_frames < b_frames {
        (a, a_frames, b_frames)
    } else {
        (b, b_frames, a_frames)
    };

    let mut writer = WavWriter::append(path)
        .with_context(|| format!("打开录音文件以补齐长度失败：{}", path.display()))?;
    for _ in have..target {
        writer.write_sample(0i16).context("补齐静音失败")?;
    }
    writer.finalize().context("完成补齐静音失败")?;
    Ok(())
}

fn track_frames(path: &Path) -> Result<u64> {
    let reader = WavReader::open(path)
        .with_context(|| format!("打开录音文件失败：{}", path.display()))?;
    Ok(reader.duration() as u64)
}

// ---------------------------------------------------------------------------
// 设备枚举与选择
// ---------------------------------------------------------------------------

/// 列出所有输入（麦克风）与输出（扬声器）设备。
pub fn list_audio_devices() -> AudioDeviceList {
    let host = cpal::default_host();
    let default_input = host.default_input_device().and_then(|d| d.name().ok());
    let default_output = host.default_output_device().and_then(|d| d.name().ok());

    AudioDeviceList {
        inputs: collect_devices(host.input_devices(), default_input.as_deref()),
        outputs: collect_devices(host.output_devices(), default_output.as_deref()),
    }
}

fn collect_devices(
    devices: Result<impl Iterator<Item = Device>, cpal::DevicesError>,
    default: Option<&str>,
) -> Vec<AudioDeviceInfo> {
    let mut out = Vec::new();
    if let Ok(devices) = devices {
        for device in devices {
            if let Ok(name) = device.name() {
                out.push(AudioDeviceInfo {
                    is_default: default == Some(name.as_str()),
                    name,
                });
            }
        }
    }
    out
}

/// 把采集目标解析成具体的 cpal 设备与流配置。
fn resolve_target(target: &CaptureTarget) -> Result<(Device, SupportedStreamConfig)> {
    let host = cpal::default_host();
    match target {
        CaptureTarget::Input(name) => {
            let device = select_device(
                host.input_devices(),
                host.default_input_device(),
                name.as_deref(),
                "麦克风",
            )?;
            let config = device
                .default_input_config()
                .context("读取麦克风默认配置失败")?;
            Ok((device, config))
        }
        CaptureTarget::Loopback(name) => {
            // 输出设备 + build_input_stream = WASAPI loopback（cpal 自动开启）。
            let device = select_device(
                host.output_devices(),
                host.default_output_device(),
                name.as_deref(),
                "扬声器",
            )?;
            let config = device
                .default_output_config()
                .context("读取扬声器默认配置失败")?;
            Ok((device, config))
        }
    }
}

/// 按名字挑设备；找不到时退回系统默认设备。
fn select_device(
    devices: Result<impl Iterator<Item = Device>, cpal::DevicesError>,
    default: Option<Device>,
    wanted: Option<&str>,
    kind: &str,
) -> Result<Device> {
    if let Some(wanted) = wanted {
        if let Ok(devices) = devices {
            for device in devices {
                if device.name().ok().as_deref() == Some(wanted) {
                    return Ok(device);
                }
            }
        }
    }
    default.ok_or_else(|| match wanted {
        Some(name) => anyhow!("找不到{kind}设备「{name}」，请在设置里重新选择"),
        None => anyhow!("没有找到可用的{kind}设备"),
    })
}

// ---------------------------------------------------------------------------
// 采集线程
// ---------------------------------------------------------------------------

/// 采集线程：建流 → 播放 → 等待停止信号 → 收尾。
fn capture_thread(
    target: CaptureTarget,
    stop_rx: Receiver<()>,
    path: PathBuf,
    stats: Arc<Stats>,
    ready: Sender<Result<u32, String>>,
    reference: Option<Arc<Stats>>,
) -> Result<()> {
    let (device, supported) = match resolve_target(&target) {
        Ok(pair) => pair,
        Err(error) => {
            let message = error.to_string();
            let _ = ready.send(Err(message.clone()));
            return Err(anyhow!(message));
        }
    };

    let sample_format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = config.channels;
    let sample_rate = config.sample_rate.0;

    // writer 线程：独占 WavWriter，边收边写。
    let spec = WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: WavFormat::Int,
    };
    let writer = WavWriter::create(&path, spec).context("创建录音文件失败")?;
    let (samples_tx, samples_rx) = mpsc::channel::<Vec<i16>>();
    let writer_stats = Arc::clone(&stats);
    let writer_thread = std::thread::spawn(move || {
        write_loop(writer, samples_rx, writer_stats, reference, sample_rate)
    });

    let on_error = move |error: cpal::StreamError| {
        eprintln!("录音设备错误: {error}");
    };

    let stream = match sample_format {
        SampleFormat::F32 => {
            let tx = samples_tx.clone();
            let stats = Arc::clone(&stats);
            device.build_input_stream(
                &config,
                move |data: &[f32], _: &_| handle_chunk(to_mono_f32(data, channels), &stats, &tx),
                on_error,
                None,
            )
        }
        SampleFormat::I16 => {
            let tx = samples_tx.clone();
            let stats = Arc::clone(&stats);
            device.build_input_stream(
                &config,
                move |data: &[i16], _: &_| handle_chunk(to_mono_i16(data, channels), &stats, &tx),
                on_error,
                None,
            )
        }
        SampleFormat::U16 => {
            let tx = samples_tx.clone();
            let stats = Arc::clone(&stats);
            device.build_input_stream(
                &config,
                move |data: &[u16], _: &_| handle_chunk(to_mono_u16(data, channels), &stats, &tx),
                on_error,
                None,
            )
        }
        other => {
            let message = format!("不支持的采样格式：{other:?}");
            let _ = ready.send(Err(message.clone()));
            return Err(anyhow!(message));
        }
    }
    .context("创建音频采集流失败")?;

    stream.play().context("启动音频采集失败")?;
    // 只保留 stream 内部持有的 sender，stop 时随 stream 一起释放。
    drop(samples_tx);

    // 通知调用方设备已就绪；调用方放弃时忽略错误。
    let _ = ready.send(Ok(sample_rate));

    // 阻塞等待停止信号；发送端被 drop 也视为停止。
    let _ = stop_rx.recv();
    drop(stream);

    writer_thread
        .join()
        .map_err(|_| anyhow!("写盘线程异常退出"))?
        .context("写入录音文件失败")?;
    Ok(())
}

/// 写盘循环：收到一批写一批，channel 关闭后补写 WAV 头。
///
/// `reference` 仅系统声轨传入（麦克风的统计量）。WASAPI loopback 在没有音频渲染时
/// 不投递任何数据，会导致系统轨短于麦克风轨、时间轴错位；这里按麦克风的已写样本数
/// 把系统轨补静音对齐。暂停时两路一起冻结，所以不需要特判暂停。
fn write_loop(
    mut writer: WavWriter<std::io::BufWriter<std::fs::File>>,
    rx: Receiver<Vec<i16>>,
    stats: Arc<Stats>,
    reference: Option<Arc<Stats>>,
    sample_rate: u32,
) -> Result<()> {
    let margin = sample_rate as u64 * SYSTEM_PAD_MARGIN_MS / 1000;

    loop {
        // 有参照时用带超时的收包，好在空档里定期补静音；否则直接阻塞。
        let chunk = if reference.is_some() {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(chunk) => Some(chunk),
                // 收尾时不再留余量，尽量让两轨长度一致。
                Err(RecvTimeoutError::Disconnected) => {
                    pad_to_reference(&mut writer, &stats, reference.as_ref(), 0)?;
                    break;
                }
                Err(RecvTimeoutError::Timeout) => None,
            }
        } else {
            match rx.recv() {
                Ok(chunk) => Some(chunk),
                Err(_) => break,
            }
        };

        if let Some(chunk) = chunk {
            for &sample in &chunk {
                writer.write_sample(sample).context("写入采样失败")?;
            }
            stats
                .written_samples
                .fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }

        pad_to_reference(&mut writer, &stats, reference.as_ref(), margin)?;
    }

    writer.finalize().context("完成录音文件失败")?;
    Ok(())
}

/// 若本轨落后参照轨超过 `margin` 个样本，补静音追平。
fn pad_to_reference(
    writer: &mut WavWriter<std::io::BufWriter<std::fs::File>>,
    stats: &Stats,
    reference: Option<&Arc<Stats>>,
    margin: u64,
) -> Result<()> {
    let Some(reference) = reference else {
        return Ok(());
    };
    let written = stats.written_samples.load(Ordering::Relaxed);
    let target = reference.written_samples.load(Ordering::Relaxed);
    if written + margin >= target {
        return Ok(());
    }
    let pad = target - written;
    for _ in 0..pad {
        writer.write_sample(0i16).context("补齐静音失败")?;
    }
    stats.written_samples.fetch_add(pad, Ordering::Relaxed);
    Ok(())
}

/// 处理一块采集数据：更新电平、按需送写盘。
fn handle_chunk(mono: Vec<f32>, stats: &Stats, tx: &Sender<Vec<i16>>) {
    if stats.paused.load(Ordering::Relaxed) {
        // 暂停期间不写盘，时长自然不增长；电平归零避免界面误显示。
        stats.rms.store(0f32.to_bits(), Ordering::Relaxed);
        stats.peak.store(0f32.to_bits(), Ordering::Relaxed);
        return;
    }
    let (rms, peak) = levels(&mono);
    stats.rms.store(rms.to_bits(), Ordering::Relaxed);
    stats.peak.store(peak.to_bits(), Ordering::Relaxed);

    let pcm: Vec<i16> = mono
        .into_iter()
        .map(|value| (value.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
        .collect();
    let _ = tx.send(pcm);
}

/// 均方根与峰值（输入范围 -1.0 ~ 1.0）。
fn levels(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }
    let mut sum_sq = 0f64;
    let mut peak = 0f32;
    for &sample in samples {
        let magnitude = sample.abs();
        if magnitude > peak {
            peak = magnitude;
        }
        sum_sq += (sample as f64) * (sample as f64);
    }
    ((sum_sq / samples.len() as f64).sqrt() as f32, peak)
}

/// 多声道降为单声道（各声道取平均）。
fn to_mono_f32(data: &[f32], channels: u16) -> Vec<f32> {
    data.chunks(channels as usize)
        .map(|frame| frame.iter().copied().sum::<f32>() / frame.len() as f32)
        .collect()
}

fn to_mono_i16(data: &[i16], channels: u16) -> Vec<f32> {
    data.chunks(channels as usize)
        .map(|frame| {
            let sum: i32 = frame.iter().map(|&value| value as i32).sum();
            (sum as f32 / frame.len() as f32) / i16::MAX as f32
        })
        .collect()
}

fn to_mono_u16(data: &[u16], channels: u16) -> Vec<f32> {
    data.chunks(channels as usize)
        .map(|frame| {
            let sum: i32 = frame.iter().map(|&value| value as i32 - 32768).sum();
            (sum as f32 / frame.len() as f32) / i16::MAX as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_is_averaged_to_mono() {
        // 左右声道 (0.5, -0.5) → 0.0；(1.0, 1.0) → 1.0
        let mono = to_mono_f32(&[0.5, -0.5, 1.0, 1.0], 2);
        assert_eq!(mono.len(), 2);
        assert!(mono[0].abs() < 1e-6);
        assert!((mono[1] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn mono_passthrough_keeps_values() {
        let mono = to_mono_f32(&[0.25, -0.75], 1);
        assert_eq!(mono, vec![0.25, -0.75]);
    }

    #[test]
    fn i16_is_normalised_to_unit_range() {
        let mono = to_mono_i16(&[i16::MAX, i16::MIN], 1);
        assert!((mono[0] - 1.0).abs() < 1e-4);
        assert!((mono[1] + 1.0).abs() < 1e-4);
    }

    #[test]
    fn u16_is_centred_before_normalising() {
        // u16 的无符号中点 32768 应对应静音
        let mono = to_mono_u16(&[32768, 65535], 1);
        assert!(mono[0].abs() < 1e-4);
        assert!(mono[1] > 0.99);
    }

    #[test]
    fn levels_reports_rms_and_peak() {
        let (rms, peak) = levels(&[1.0, -1.0, 1.0, -1.0]);
        assert!((rms - 1.0).abs() < 1e-6);
        assert!((peak - 1.0).abs() < 1e-6);

        let (rms, peak) = levels(&[0.5, -0.5]);
        assert!((rms - 0.5).abs() < 1e-6);
        assert!((peak - 0.5).abs() < 1e-6);
    }

    #[test]
    fn levels_of_silence_is_zero() {
        assert_eq!(levels(&[]), (0.0, 0.0));
        assert_eq!(levels(&[0.0, 0.0]), (0.0, 0.0));
    }

    #[test]
    fn snapshot_of_idle_recorder_is_idle() {
        let recorder = Recorder::new();
        let snapshot = recorder.snapshot();
        assert_eq!(snapshot.state, RecorderState::Idle);
        assert_eq!(snapshot.duration_secs, 0.0);
        assert!(!snapshot.capturing_system);
        assert_eq!(snapshot.mic_rms, 0.0);
        assert_eq!(snapshot.system_rms, 0.0);
    }

    #[test]
    fn stopping_without_starting_is_an_error() {
        let recorder = Recorder::new();
        assert!(recorder.stop().is_err());
    }

    #[test]
    fn pausing_without_starting_is_an_error() {
        let recorder = Recorder::new();
        assert!(recorder.pause().is_err());
        assert!(recorder.resume().is_err());
    }

    #[test]
    fn stats_report_levels_and_duration() {
        let stats = Stats::new();
        assert_eq!(stats.levels(), (0.0, 0.0));
        assert_eq!(stats.duration_secs(48_000), 0.0);

        stats.rms.store(0.5f32.to_bits(), Ordering::Relaxed);
        stats.peak.store(0.8f32.to_bits(), Ordering::Relaxed);
        stats.written_samples.store(24_000, Ordering::Relaxed);
        assert!((stats.levels().0 - 0.5).abs() < 1e-6);
        assert!((stats.levels().1 - 0.8).abs() < 1e-6);
        assert!((stats.duration_secs(48_000) - 0.5).abs() < 1e-9);
    }

    /// 建一个临时 WAV，返回 (目录守卫, 路径)。
    fn temp_wav(name: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        (dir, path)
    }

    fn read_wav(path: &std::path::Path) -> Vec<i16> {
        let mut reader = hound::WavReader::open(path).unwrap();
        reader.samples::<i16>().map(|s| s.unwrap()).collect()
    }

    /// 参照轨（麦克风）领先时，系统轨应当被补静音对齐。
    #[test]
    fn system_track_is_padded_with_silence_to_follow_the_reference() {
        let (_dir, path) = temp_wav("system.wav");
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: WavFormat::Int,
        };
        let writer = WavWriter::create(&path, spec).unwrap();

        let stats = Arc::new(Stats::new());
        let reference = Arc::new(Stats::new());
        let (tx, rx) = mpsc::channel::<Vec<i16>>();

        let writer_stats = Arc::clone(&stats);
        let writer_reference = Arc::clone(&reference);
        let handle = std::thread::spawn(move || {
            write_loop(writer, rx, writer_stats, Some(writer_reference), 48_000)
        });

        // 麦克风已经录了 2 秒，系统声一个样本都没有（loopback 空档）。
        reference.written_samples.store(96_000, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(250));
        drop(tx);
        handle.join().unwrap().unwrap();

        let samples = read_wav(&path);
        let margin = 48_000 * SYSTEM_PAD_MARGIN_MS / 1000;
        // 补到「落后余量」为止，不会超过参照轨。
        assert!(
            samples.len() as u64 >= 96_000 - margin - 1,
            "补得太少：{}",
            samples.len()
        );
        assert!(samples.len() as u64 <= 96_000, "补过头：{}", samples.len());
        assert!(samples.iter().all(|&s| s == 0), "补的应当是静音");
        assert_eq!(
            stats.written_samples.load(Ordering::Relaxed) as usize,
            samples.len()
        );
    }

    /// 真实样本先写入，静音补在后面，顺序不能颠倒。
    #[test]
    fn system_track_writes_real_samples_before_padding() {
        let (_dir, path) = temp_wav("system.wav");
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: WavFormat::Int,
        };
        let writer = WavWriter::create(&path, spec).unwrap();

        let stats = Arc::new(Stats::new());
        let reference = Arc::new(Stats::new());
        let (tx, rx) = mpsc::channel::<Vec<i16>>();

        let writer_stats = Arc::clone(&stats);
        let writer_reference = Arc::clone(&reference);
        let handle = std::thread::spawn(move || {
            write_loop(writer, rx, writer_stats, Some(writer_reference), 48_000)
        });

        tx.send(vec![1_000i16; 480]).unwrap();
        reference.written_samples.store(48_000, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(250));
        drop(tx);
        handle.join().unwrap().unwrap();

        let samples = read_wav(&path);
        assert!(samples.len() > 480, "应当补了静音：{}", samples.len());
        assert!(
            samples[..480].iter().all(|&s| s == 1_000),
            "真实样本应当排在前面"
        );
        assert!(samples[480..].iter().all(|&s| s == 0), "之后应当全是静音");
    }

    /// 麦克风轨没有参照，不应该补静音。
    #[test]
    fn mic_track_is_not_padded() {
        let (_dir, path) = temp_wav("microphone.wav");
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: WavFormat::Int,
        };
        let writer = WavWriter::create(&path, spec).unwrap();

        let stats = Arc::new(Stats::new());
        let (tx, rx) = mpsc::channel::<Vec<i16>>();

        let writer_stats = Arc::clone(&stats);
        let handle =
            std::thread::spawn(move || write_loop(writer, rx, writer_stats, None, 48_000));

        tx.send(vec![500i16; 480]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        drop(tx);
        handle.join().unwrap().unwrap();

        assert_eq!(read_wav(&path).len(), 480);
    }

    fn write_wav_file(path: &std::path::Path, frames: usize, value: i16) {
        let spec = WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: WavFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec).unwrap();
        for _ in 0..frames {
            writer.write_sample(value).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn align_track_lengths_pads_the_shorter_track_with_silence() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.wav");
        let system = dir.path().join("system.wav");
        write_wav_file(&mic, 4_800, 1_000);
        write_wav_file(&system, 4_320, 2_000);

        align_track_lengths(&mic, &system).unwrap();

        assert_eq!(read_wav(&mic).len(), 4_800);
        let system_samples = read_wav(&system);
        assert_eq!(system_samples.len(), 4_800);
        assert!(system_samples[..4_320].iter().all(|&s| s == 2_000));
        assert!(system_samples[4_320..].iter().all(|&s| s == 0));
    }

    #[test]
    fn align_track_lengths_also_pads_the_mic_when_it_is_shorter() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.wav");
        let system = dir.path().join("system.wav");
        write_wav_file(&mic, 1_000, 1_000);
        write_wav_file(&system, 1_500, 2_000);

        align_track_lengths(&mic, &system).unwrap();

        let mic_samples = read_wav(&mic);
        assert_eq!(mic_samples.len(), 1_500);
        assert!(mic_samples[..1_000].iter().all(|&s| s == 1_000));
        assert!(mic_samples[1_000..].iter().all(|&s| s == 0));
    }

    #[test]
    fn align_track_lengths_is_a_noop_when_already_equal() {
        let dir = tempfile::tempdir().unwrap();
        let mic = dir.path().join("microphone.wav");
        let system = dir.path().join("system.wav");
        write_wav_file(&mic, 1_000, 1_000);
        write_wav_file(&system, 1_000, 2_000);

        align_track_lengths(&mic, &system).unwrap();

        assert_eq!(read_wav(&mic).len(), 1_000);
        assert_eq!(read_wav(&system).len(), 1_000);
    }
}
