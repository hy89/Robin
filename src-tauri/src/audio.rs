//! 音频容器识别与解码。
//!
//! FunASR 自带的解码器只认 **wav / mp3 / flac**，而用户手上的音频经常是别的容器：
//! 手机录音（m4a）、从视频里抠出来的分片（m4s）、微信语音…… 而且扩展名还常常是错的
//! （把 `xxx.m4s` 改成 `xxx.mp3` 这种）。
//!
//! 所以这里**只按魔数判断真实容器**，不看扩展名：
//! - wav / mp3 / flac → 原样交给 FunASR（导入时顺手把落盘扩展名改成真实的）
//! - MP4 家族（mp4 / m4a / m4s / mov）→ 用 symphonia 解成临时 WAV
//! - 认得出但不支持（ogg / adts-aac）→ 给一句说人话的报错，而不是把 FunASR 的 stderr 甩出去
//! - 认不出 → 不拦，交给 FunASR 自己试（宁可让它报错，也不要误杀一个其实能读的文件）

use anyhow::{anyhow, Context, Result};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// 按魔数识别出的容器类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Wav,
    Mp3,
    Flac,
    /// MP4 / M4A / M4S / MOV，都属于 ISO BMFF。
    IsoBmff,
    Ogg,
    /// 裸 ADTS AAC（`.aac`）。
    AdtsAac,
    Unknown,
}

impl Container {
    /// FunASR 自己能读的容器。
    pub fn is_native(self) -> bool {
        matches!(self, Container::Wav | Container::Mp3 | Container::Flac)
    }

    /// 需要先用 symphonia 解码的容器。
    pub fn needs_decode(self) -> bool {
        matches!(self, Container::IsoBmff)
    }

    pub fn label(self) -> &'static str {
        match self {
            Container::Wav => "WAV",
            Container::Mp3 => "MP3",
            Container::Flac => "FLAC",
            Container::IsoBmff => "MP4 / M4A",
            Container::Ogg => "Ogg",
            Container::AdtsAac => "AAC (ADTS)",
            Container::Unknown => "未知格式",
        }
    }

    /// 落盘时该用的扩展名；认不出来就返回 `None`（保留用户原来的）。
    pub fn extension(self) -> Option<&'static str> {
        match self {
            Container::Wav => Some("wav"),
            Container::Mp3 => Some("mp3"),
            Container::Flac => Some("flac"),
            // 音频优先的 MP4 一律按 m4a 归档，比留着被改错的 .mp3 诚实。
            Container::IsoBmff => Some("m4a"),
            Container::Ogg => Some("ogg"),
            Container::AdtsAac => Some("aac"),
            Container::Unknown => None,
        }
    }

    /// 给 symphonia 的探测提示（它只是加权，真正认容器还是看内容）。
    fn hint_extension(self) -> Option<&'static str> {
        match self {
            Container::IsoBmff => Some("m4a"),
            Container::Ogg => Some("ogg"),
            _ => None,
        }
    }
}

/// 读文件头判断真实容器。
pub fn sniff(path: &Path) -> Container {
    let Ok(mut file) = File::open(path) else {
        return Container::Unknown;
    };
    let mut buffer = [0u8; 16];
    let read = file.read(&mut buffer).unwrap_or(0);
    classify(&buffer[..read])
}

fn classify(head: &[u8]) -> Container {
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return Container::Wav;
    }
    if head.len() >= 4 && &head[0..4] == b"fLaC" {
        return Container::Flac;
    }
    if head.len() >= 4 && &head[0..4] == b"OggS" {
        return Container::Ogg;
    }
    // ISO BMFF：第 4~8 字节固定是 `ftyp`（前面是 4 字节 box 长度）
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return Container::IsoBmff;
    }
    // MP3 常见两种开头：ID3v2 标签，或直接是帧同步
    if head.len() >= 3 && &head[0..3] == b"ID3" {
        return Container::Mp3;
    }
    if let Some(layer) = mpeg_layer(head) {
        return match layer {
            0 => Container::AdtsAac,
            1 => Container::Mp3, // MPEG Layer III
            // Layer I / II 太少见，FunASR 也不一定认，归到未知让它自己试
            _ => Container::Unknown,
        };
    }
    Container::Unknown
}

/// 从 MPEG 音频帧同步头里取 layer 位（0 = ADTS AAC，1 = Layer III）。
fn mpeg_layer(head: &[u8]) -> Option<u8> {
    if head.len() < 2 || head[0] != 0xFF || (head[1] & 0xE0) != 0xE0 {
        return None;
    }
    // 版本号 01 是保留值，出现就说明不是真的帧同步
    if (head[1] >> 3) & 0x03 == 1 {
        return None;
    }
    Some((head[1] >> 1) & 0x03)
}

/// 「这个文件我读不了」的完整说明，直接可以展示给用户。
pub fn unsupported_message(path: &Path, container: Container) -> String {
    format!(
        "「{}」的实际格式是 {}，不是扩展名写的那个。\
         内置解码只覆盖 WAV / MP3 / FLAC 和 MP4 / M4A（会自动转码），\
         请先把它转成 WAV 或 MP3 再导入。",
        file_label(path),
        container.label()
    )
}

/// 文件名（取不到就退回完整路径）。
fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// 解码后的规格。
#[derive(Debug, Clone)]
pub struct DecodedInfo {
    pub path: PathBuf,
    pub sample_rate: u32,
    pub channels: usize,
    pub frames: u64,
    pub duration_secs: f64,
}

/// 交给 FunASR 的音频。临时文件在 `Drop` 时删掉。
#[derive(Debug)]
pub struct PreparedAudio {
    pub path: PathBuf,
    temporary: bool,
}

impl Drop for PreparedAudio {
    fn drop(&mut self) {
        if self.temporary {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// 把音频准备成 FunASR 能读的样子。
///
/// 原生格式直接返回原路径（不复制）；MP4 家族解到临时 WAV；认得出的不支持格式直接报错。
pub fn prepare_for_asr(source: &Path) -> Result<PreparedAudio> {
    let container = sniff(source);
    if container.needs_decode() {
        let target = temp_wav_path();
        decode_to_wav(source, Some(&target)).with_context(|| {
            format!(
                "「{}」是 {} 容器，内置解码器没能解开它（可能是不支持的编码）。\
                 可以先用工具把它转成 WAV 或 MP3。",
                file_label(source),
                container.label()
            )
        })?;
        return Ok(PreparedAudio {
            path: target,
            temporary: true,
        });
    }
    if container.is_native() || container == Container::Unknown {
        return Ok(PreparedAudio {
            path: source.to_path_buf(),
            temporary: false,
        });
    }
    Err(anyhow!("{}", unsupported_message(source, container)))
}

/// 把任意容器解码成 **16-bit 单声道 WAV**（和录音落盘保持同一种规格）。
///
/// `target` 为 `None` 时写临时文件，并把路径放在返回值里（调用方负责删）。
pub fn decode_to_wav(source: &Path, target: Option<&Path>) -> Result<DecodedInfo> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::codecs::CodecParameters;
    use symphonia::core::errors::Error as SymphoniaError;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::{FormatOptions, TrackType};
    use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
    use symphonia::core::meta::MetadataOptions;

    let container = sniff(source);
    let path = match target {
        Some(path) => path.to_path_buf(),
        None => temp_wav_path(),
    };

    let file = File::open(source).with_context(|| format!("打开音频失败：{}", source.display()))?;
    let mut hint = Hint::new();
    if let Some(extension) = container.hint_extension() {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut reader = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .context("识别音频容器失败")?;

    let track = reader
        .first_track_known_codec(TrackType::Audio)
        .ok_or_else(|| anyhow!("文件里没有音频轨道"))?;
    let track_id = track.id;
    let mut params = match track.codec_params.as_ref() {
        Some(CodecParameters::Audio(params)) => params.clone(),
        _ => return Err(anyhow!("音频轨道缺少编码参数")),
    };
    let registry = symphonia::default::get_codecs();
    let mut decoder = match registry.make_audio_decoder(&params, &AudioDecoderOptions::default()) {
        Ok(decoder) => decoder,
        Err(first_error) => {
            // HE-AAC（显式 SBR）symphonia 直接拒收，见 `aac_lc_downgrade` 的说明。
            let Some(downgraded) = params.extra_data.as_deref().and_then(aac_lc_downgrade) else {
                return Err(first_error).context("这个音频的编码暂时解不了");
            };
            params.extra_data = Some(downgraded.into());
            registry
                .make_audio_decoder(&params, &AudioDecoderOptions::default())
                .context("这个音频的编码暂时解不了")?
        }
    };

    let mut writer: Option<hound::WavWriter<std::io::BufWriter<File>>> = None;
    let mut sample_rate = 0u32;
    let mut channels = 1usize;
    let mut frames = 0u64;
    let mut samples: Vec<f32> = Vec::new();

    while let Some(packet) = reader.next_packet()? {
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // 单个包坏了就丢掉继续，不要整段失败
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(error) => return Err(error).context("解码音频失败"),
        };
        let rate = decoded.spec().rate();
        let channel_count = decoded.spec().channels().count().max(1);
        if writer.is_none() {
            if rate == 0 {
                return Err(anyhow!("音频采样率无效"));
            }
            sample_rate = rate;
            channels = channel_count;
            writer = Some(
                hound::WavWriter::create(
                    &path,
                    hound::WavSpec {
                        channels: 1,
                        sample_rate: rate,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )
                .context("创建转码临时文件失败")?,
            );
        }
        samples.clear();
        decoded.copy_to_vec_interleaved(&mut samples);
        let Some(writer) = writer.as_mut() else {
            continue;
        };
        for frame in samples.chunks(channel_count) {
            let mixed = frame.iter().sum::<f32>() / channel_count as f32;
            let clamped = (mixed.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
            writer.write_sample(clamped)?;
            frames += 1;
        }
    }

    let Some(writer) = writer else {
        return Err(anyhow!("没有解出任何音频数据"));
    };
    writer.finalize()?;

    Ok(DecodedInfo {
        path,
        sample_rate,
        channels,
        frames,
        duration_secs: if sample_rate > 0 {
            frames as f64 / f64::from(sample_rate)
        } else {
            0.0
        },
    })
}

/// 临时 WAV 路径：进程号 + 自增序号，避免同一秒内多次解码撞名。
fn temp_wav_path() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("robin-decode-{}-{sequence}.wav", std::process::id()))
}

/// AudioSpecificConfig 的采样率表。
const AAC_SAMPLE_RATES: [u32; 13] = [
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

/// 把 HE-AAC（显式 SBR）的 AudioSpecificConfig 降级成 AAC-LC。
///
/// symphonia 的 AAC 解码器只做 AAC-LC，遇到 HE-AAC 会直接报 `aac too complex`。
/// 但 HE-AAC 的载荷本来就是「**半采样率的 AAC-LC 核心** + SBR 高频重建」：
/// 把 ASC 里的对象类型从 5 改回核心层的类型（丢掉扩展字段），解码器就能解出核心层 ——
/// 采样率减半、高频有损失，但语音转写完全够用（FunASR 本来也会降到 16kHz）。
///
/// 只在能确认是**显式 SBR**（扩展采样率正好是核心的 2 倍）时才降级，其余一律返回 `None`：
/// 猜错的代价是解出一段音高不对的音频，而那种错误用户很难发现。
fn aac_lc_downgrade(asc: &[u8]) -> Option<Vec<u8>> {
    let mut reader = BitReader::new(asc);
    let object_type = reader.read(5)?;
    // 只处理显式 SBR（5）。隐式 SBR 不会写在这里，25/29 等其它变体不猜。
    if object_type != 5 {
        return None;
    }
    let core_rate_index = reader.read(4)?;
    let channels = reader.read(4)?;
    let extension_rate_index = reader.read(4)?;
    let base_object_type = reader.read(5)?;
    // 22（ER BSAC）后面还跟着扩展声道字段，布局不同，不猜。
    if base_object_type == 22 {
        return None;
    }
    let core_rate = *AAC_SAMPLE_RATES.get(core_rate_index as usize)?;
    let extension_rate = *AAC_SAMPLE_RATES.get(extension_rate_index as usize)?;
    // SBR 的定义就是输出采样率翻倍；对不上说明我们对这段 ASC 的理解是错的。
    if extension_rate != core_rate * 2 {
        return None;
    }

    let mut writer = BitWriter::default();
    writer.write(base_object_type, 5);
    writer.write(core_rate_index, 4);
    writer.write(channels, 4);
    // 剩下的就是 GASpecificConfig，原样搬过去。
    while reader.remaining() >= 8 {
        writer.write(reader.read(8)?, 8);
    }
    let tail = reader.remaining();
    if tail > 0 {
        writer.write(reader.read(tail)?, tail);
    }
    Some(writer.bytes)
}

/// 从 `AudioSpecificConfig` 里按位读字段。
struct BitReader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn read(&mut self, count: usize) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            let byte = self.bytes.get(self.position / 8)?;
            let bit = (byte >> (7 - (self.position % 8))) & 1;
            value = (value << 1) | u32::from(bit);
            self.position += 1;
        }
        Some(value)
    }

    fn remaining(&self) -> usize {
        self.bytes.len() * 8 - self.position
    }
}

/// 按位拼字节，末尾不足一字节的部分补 0。
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    position: usize,
}

impl BitWriter {
    fn write(&mut self, value: u32, count: usize) {
        for shift in (0..count).rev() {
            if self.position % 8 == 0 {
                self.bytes.push(0);
            }
            let bit = ((value >> shift) & 1) as u8;
            let last = self.bytes.len() - 1;
            self.bytes[last] |= bit << (7 - (self.position % 8));
            self.position += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_wav_by_magic() {
        let mut head = Vec::from(*b"RIFF");
        head.extend_from_slice(&[0, 0, 0, 0]);
        head.extend_from_slice(b"WAVEfmt ");
        assert_eq!(classify(&head), Container::Wav);
    }

    #[test]
    fn classifies_flac_and_ogg() {
        assert_eq!(classify(b"fLaC\x00\x00\x00\x22"), Container::Flac);
        assert_eq!(classify(b"OggS\x00\x02\x00\x00"), Container::Ogg);
    }

    #[test]
    fn classifies_iso_bmff_by_ftyp() {
        // 用户那个把 .m4s 改成 .mp3 的文件：`\x00\x00\x00\x24ftypisom`
        let mut head = vec![0, 0, 0, 0x24];
        head.extend_from_slice(b"ftypisom");
        assert_eq!(classify(&head), Container::IsoBmff);
    }

    #[test]
    fn classifies_mp3_by_id3_and_by_frame_sync() {
        assert_eq!(classify(b"ID3\x04\x00\x00\x00\x00\x00\x00"), Container::Mp3);
        // 0xFF 0xFB = 1111 1111 1111 1011 → layer III
        assert_eq!(classify(&[0xFF, 0xFB, 0x90, 0x00]), Container::Mp3);
    }

    #[test]
    fn classifies_adts_aac_separately_from_mp3() {
        // 0xFF 0xF1 = 1111 1111 1111 0001 → layer 00 = ADTS AAC
        assert_eq!(classify(&[0xFF, 0xF1, 0x50, 0x80]), Container::AdtsAac);
    }

    #[test]
    fn unknown_head_is_not_misclassified() {
        assert_eq!(classify(b"\x00\x01\x02\x03\x04\x05\x06\x07"), Container::Unknown);
        assert_eq!(classify(b""), Container::Unknown);
    }

    #[test]
    fn only_wav_mp3_flac_are_native_to_funasr() {
        assert!(Container::Wav.is_native());
        assert!(Container::Mp3.is_native());
        assert!(Container::Flac.is_native());
        assert!(!Container::IsoBmff.is_native());
        assert!(!Container::Ogg.is_native());
        assert!(Container::IsoBmff.needs_decode());
    }

    #[test]
    fn unsupported_message_names_the_real_format() {
        let message = unsupported_message(Path::new("C:/x/录音.aac"), Container::AdtsAac);
        assert!(message.contains("录音.aac"));
        assert!(message.contains("AAC (ADTS)"));
    }

    #[test]
    fn prepare_passes_native_files_through_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp3");
        std::fs::write(&path, b"ID3\x04\x00\x00\x00\x00\x00\x00rest").unwrap();

        let prepared = prepare_for_asr(&path).unwrap();
        assert_eq!(prepared.path, path);
        drop(prepared);
        // 原文件不该被删
        assert!(path.exists());
    }

    #[test]
    fn prepare_rejects_a_known_unsupported_container() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.ogg");
        std::fs::write(&path, b"OggS\x00\x02\x00\x00\x00\x00\x00\x00").unwrap();

        let error = prepare_for_asr(&path).unwrap_err().to_string();
        assert!(error.contains("Ogg"), "实际报错：{error}");
    }

    #[test]
    fn he_aac_config_is_downgraded_to_lc() {
        // 用户那个 m4s 文件的真实 ASC：AOT=5(HE-AAC/SBR)、核心 22050Hz、2 声道、扩展 44100Hz
        let downgraded = aac_lc_downgrade(&[0x2b, 0x92, 0x08, 0x00]).unwrap();
        assert_eq!(downgraded, vec![0x13, 0x90, 0x00]);

        // 降级后应当能被解析成 AAC-LC @ 22050Hz
        let mut reader = BitReader::new(&downgraded);
        assert_eq!(reader.read(5).unwrap(), 2);
        assert_eq!(AAC_SAMPLE_RATES[reader.read(4).unwrap() as usize], 22050);
        assert_eq!(reader.read(4).unwrap(), 2);
    }

    #[test]
    fn downgrade_is_skipped_when_it_does_not_look_like_explicit_sbr() {
        // AOT=2 已经是 LC，不需要降级
        assert!(aac_lc_downgrade(&[0x13, 0x90, 0x00]).is_none());
        // 扩展采样率不是核心的两倍 → 理解有误，宁可不猜
        // AOT=5、核心 22050(idx 7)、2 声道、扩展 48000(idx 3)
        let mut writer = BitWriter::default();
        writer.write(5, 5);
        writer.write(7, 4);
        writer.write(2, 4);
        writer.write(3, 4);
        writer.write(2, 5);
        assert!(aac_lc_downgrade(&writer.bytes).is_none());
        // 数据不够长
        assert!(aac_lc_downgrade(&[0x2b]).is_none());
    }
}
