//! 说话人分离：把「谁在什么时间说话」贴到转写分段上。
//!
//! 两条路径，由 [`Options::fast`] 选择：
//!
//! - **fast（默认）**：拿 ASR 的 VAD 分段当窗口，逐窗算声纹，再对声纹做平均链接层次聚类。
//!   复杂度和时长近似平方，但常数很小（80 分钟 ≈ 1600 个窗口，几秒）。
//! - **sherpa**：sherpa-onnx 自带的整段分离（pyannote 分割 + 0.5 秒滑动窗 + 层次聚类）。
//!   窗口数是时长的 120 倍（80 分钟 ≈ 9600 个），距离矩阵就是 4600 万次余弦，
//!   实测 1412 秒。保留它只是为了对照验证，产品里不走。
//!
//! 为什么固定人数：实测自动阈值在真实会议录音上会把同一个人拆成几十个聚类
//! （阈值 0.5 → 70 个，0.9 → 22 个且长尾一堆 1~3 秒的幽灵），完全不可用。
//! 所以由用户当场填「几个人」，聚类直接给定簇数。

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
};

/// 每个声纹窗口的长度（秒）。
///
/// 实测（对 mac 系统标出的说话人）：3 秒 83.7%、4 秒 83.4%、5 秒 83.5%、6 秒 83.4%。
/// 声纹模型的耗时跟**音频总长**成正比，窗口长短只影响窗口数，所以 3 秒和 6 秒
/// 的耗时几乎一样（80 分钟都是 60 秒左右）—— 那就选边界更细的 3 秒。
const WINDOW_SECS: f64 = 3.0;
/// 比这更短的窗口不送进声纹模型：不足 0.4 秒时模型基本在编。
const MIN_WINDOW_SECS: f64 = 0.4;
/// 窗口数上限。聚类要存 `n × n` 的距离矩阵，2500 个窗口约 25 MB；
/// 超长会议（4 小时以上）自动放大窗口，宁可粗一点也不要把内存吃爆。
const MAX_WINDOWS: usize = 2500;

/// 一次分离需要的模型与参数。
pub struct Options {
    pub segmentation: PathBuf,
    pub embedding: PathBuf,
    /// 会议里有几个人（1~20）。
    pub speakers: u32,
    pub threads: i32,
    /// `true` 走快速路径（VAD 窗口 + 层次聚类），`false` 走 sherpa 整段分离。
    pub fast: bool,
}

/// 分离出来的一段：`[start, end)` 秒，属于 `speaker`（0 基）。
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub speaker: u32,
}

/// 跑一次分离。`pieces` 是 ASR 的 VAD 分段（快速路径用它当窗口来源）。
pub fn run(audio: &Path, pieces: &[(f64, f64, String)], options: &Options) -> Result<Vec<Segment>> {
    let (rate, samples) = crate::asr::read_wav(audio)?;
    let samples = if rate == 16_000 {
        samples
    } else {
        let resampler = sherpa_onnx::LinearResampler::create(rate, 16_000)
            .with_context(|| format!("创建重采样器失败（{rate} Hz → 16000 Hz）"))?;
        resampler.resample(&samples, true)
    };

    if options.fast {
        run_fast(&samples, pieces, options)
    } else {
        run_sherpa(&samples, options)
    }
}

// ---------------------------------------------------------------------------
// 快速路径：VAD 窗口 + 声纹 + 平均链接聚类
// ---------------------------------------------------------------------------

/// 把 VAD 分段切成等长窗口。
///
/// 等长切分（而不是「3 秒 + 剩 0.4 秒尾巴」）能让每个窗口都够长：
/// 30 秒的长段会变成 10 个 3 秒窗口，而不是 9 个 3 秒加一个碎片。
///
/// 窗口太长（超长会议）时整体放大，保证窗口数不超过 [`MAX_WINDOWS`]。
fn split_windows(pieces: &[(f64, f64, String)]) -> Vec<(f64, f64)> {
    let speech: f64 = pieces
        .iter()
        .map(|(start, end, _)| (end - start).max(0.0))
        .sum();
    // 每段都要向上取整，所以按「语音总长 / 上限」算出来的窗口仍可能超出上限；
    // 超了就放大 15% 再来一遍，最多几次就收敛。
    let mut window = (speech / MAX_WINDOWS as f64).max(WINDOW_SECS);
    loop {
        let windows = cut(pieces, window);
        if windows.len() <= MAX_WINDOWS || window > 600.0 {
            return windows;
        }
        window *= 1.15;
    }
}

fn cut(pieces: &[(f64, f64, String)], window: f64) -> Vec<(f64, f64)> {
    let mut windows = Vec::new();
    for (start, end, _) in pieces {
        let length = end - start;
        if length < MIN_WINDOW_SECS {
            continue;
        }
        let count = (length / window).ceil().max(1.0) as usize;
        let step = length / count as f64;
        if step < MIN_WINDOW_SECS {
            windows.push((*start, *end));
            continue;
        }
        for index in 0..count {
            let from = start + index as f64 * step;
            windows.push((from, (from + step).min(*end)));
        }
    }
    windows
}

fn run_fast(
    samples: &[f32],
    pieces: &[(f64, f64, String)],
    options: &Options,
) -> Result<Vec<Segment>> {
    let windows = split_windows(pieces);
    if windows.is_empty() {
        return Ok(Vec::new());
    }

    // 窗口只有 3 秒，ORT 的 intra-op 并行在这个尺寸上是净开销（每个窗口都要
    // 同步一次线程池）。改成「单线程算一个窗口 + 多窗口并行」，实测 80 分钟
    // 从 70 秒降到 25 秒左右。
    let workers = options.threads.clamp(1, 8) as usize;
    let config = SpeakerEmbeddingExtractorConfig {
        model: Some(options.embedding.to_string_lossy().to_string()),
        num_threads: 1,
        debug: false,
        provider: Some("cpu".to_string()),
    };
    let extractor = SpeakerEmbeddingExtractor::create(&config)
        .context("加载声纹模型失败（模型文件缺失或损坏？）")?;
    let dim = extractor.dim();
    if dim <= 0 {
        anyhow::bail!("声纹模型输出的维度异常：{dim}");
    }

    let embed_started = std::time::Instant::now();
    let (used, mut vectors) = embed_windows(samples, &windows, &extractor, workers);
    crate::logging::info(format!(
        "声纹提取完成：{} 窗（{} 线程），耗时 {:.1}s",
        used.len(),
        workers,
        embed_started.elapsed().as_secs_f64()
    ));
    if vectors.is_empty() {
        return Ok(Vec::new());
    }
    center(&mut vectors);
    let cluster_started = std::time::Instant::now();
    let labels = cluster(&vectors, options.speakers.max(1).min(20) as usize);
    crate::logging::info(format!(
        "聚类完成：{} 簇，耗时 {:.1}s",
        options.speakers.max(1),
        cluster_started.elapsed().as_secs_f64()
    ));

    Ok(used
        .into_iter()
        .zip(labels)
        .map(|((start, end), speaker)| Segment {
            start,
            end,
            speaker,
        })
        .collect())
}

/// 逐窗算声纹。窗口之间互不依赖，按 `workers` 个线程分块并行。
fn embed_windows(
    samples: &[f32],
    windows: &[(f64, f64)],
    extractor: &SpeakerEmbeddingExtractor,
    workers: usize,
) -> (Vec<(f64, f64)>, Vec<Vec<f32>>) {
    if workers <= 1 {
        return embed_chunk(samples, windows, extractor);
    }
    let chunk = windows.len().div_ceil(workers);
    let parts: Vec<(Vec<(f64, f64)>, Vec<Vec<f32>>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = windows
            .chunks(chunk)
            .map(|slice| scope.spawn(move || embed_chunk(samples, slice, extractor)))
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect()
    });

    let mut used = Vec::with_capacity(windows.len());
    let mut vectors = Vec::with_capacity(windows.len());
    for (part_used, part_vectors) in parts {
        used.extend(part_used);
        vectors.extend(part_vectors);
    }
    (used, vectors)
}

fn embed_chunk(
    samples: &[f32],
    windows: &[(f64, f64)],
    extractor: &SpeakerEmbeddingExtractor,
) -> (Vec<(f64, f64)>, Vec<Vec<f32>>) {
    let mut used = Vec::with_capacity(windows.len());
    let mut vectors = Vec::with_capacity(windows.len());
    for (start, end) in windows {
        let from = (start * 16_000.0).max(0.0) as usize;
        let to = ((end * 16_000.0) as usize).min(samples.len());
        if to <= from {
            continue;
        }
        let Some(stream) = extractor.create_stream() else {
            continue;
        };
        stream.accept_waveform(16_000, &samples[from..to]);
        stream.input_finished();
        if !extractor.is_ready(&stream) {
            continue;
        }
        let Some(mut embedding) = extractor.compute(&stream) else {
            continue;
        };
        normalize(&mut embedding);
        used.push((*start, *end));
        vectors.push(embedding);
    }
    (used, vectors)
}

fn normalize(vector: &mut [f32]) {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for value in vector.iter_mut() {
            *value /= norm;
        }
    }
}

/// 减掉全局均值再归一化。
///
/// 同一场会议的录音链路是固定的，所有声纹共享一个很强的「房间 + 麦克风」方向；
/// 不减均值时，聚类会先按这个方向切开（实测一致性从 83% 掉到 78%）。
fn center(vectors: &mut [Vec<f32>]) {
    if vectors.is_empty() {
        return;
    }
    let dim = vectors[0].len();
    let mut mean = vec![0.0_f32; dim];
    for vector in vectors.iter() {
        for (slot, value) in mean.iter_mut().zip(vector) {
            *slot += value;
        }
    }
    let n = vectors.len() as f32;
    for value in mean.iter_mut() {
        *value /= n;
    }
    for vector in vectors.iter_mut() {
        for (value, offset) in vector.iter_mut().zip(&mean) {
            *value -= *offset;
        }
        normalize(vector);
    }
}

/// 平均链接（average linkage）层次聚类，聚到 `k` 个簇。
///
/// 为什么不用 k-means：声纹分布是「一个大簇 + 几个小簇」，k-means 假设各簇球状且
/// 大小相近，实测一致性在 67%~82% 之间来回跳（取决于初始化）；平均链接稳定在 83% 左右，
/// 和 sherpa 的完整链接（84.8%）几乎持平。
///
/// 复杂度：距离矩阵 `O(n²)` 内存；每轮只扫描每行的最近邻缓存，命中时 `O(n)`，
/// 所以总时间是 `O(n²)` 级别而不是 `O(n³)`。1600 个窗口约 1 秒。
fn cluster(vectors: &[Vec<f32>], k: usize) -> Vec<u32> {
    let n = vectors.len();
    let k = k.max(1).min(n);
    if k == 1 {
        return vec![0; n];
    }
    if n <= k {
        return (0..n as u32).collect();
    }

    // 距离矩阵：余弦距离，单位向量下就是 1 - 点积。
    let mut distance = vec![0.0_f32; n * n];
    for i in 0..n {
        for j in (i + 1)..n {
            let value = (1.0 - dot(&vectors[i], &vectors[j])).max(0.0);
            distance[i * n + j] = value;
            distance[j * n + i] = value;
        }
    }

    let mut active = vec![true; n];
    let mut parent: Vec<usize> = (0..n).collect();
    let mut size = vec![1.0_f32; n];
    let mut nearest = vec![0_usize; n];
    let mut nearest_distance = vec![f32::INFINITY; n];
    for i in 0..n {
        refresh_row(i, n, &distance, &active, &mut nearest, &mut nearest_distance);
    }

    let mut clusters = n;
    while clusters > k {
        // 全局最近的一对（只扫每行的缓存，不扫整个矩阵）。
        let mut a = usize::MAX;
        let mut best = f32::INFINITY;
        for i in 0..n {
            if active[i] && nearest_distance[i] < best {
                best = nearest_distance[i];
                a = i;
            }
        }
        if a == usize::MAX {
            break;
        }
        let b = nearest[a];

        // 平均链接：按簇大小加权平均两条边。
        let total = size[a] + size[b];
        for j in 0..n {
            if !active[j] || j == a || j == b {
                continue;
            }
            let merged =
                (distance[a * n + j] * size[a] + distance[b * n + j] * size[b]) / total;
            distance[a * n + j] = merged;
            distance[j * n + a] = merged;
        }
        size[a] = total;
        parent[b] = a;
        active[b] = false;
        distance[b * n + a] = f32::INFINITY;
        distance[a * n + b] = f32::INFINITY;
        clusters -= 1;

        // 只有「最近邻是 a 或 b」的行需要重算。
        for i in 0..n {
            if !active[i] || i == a {
                continue;
            }
            if nearest[i] == a || nearest[i] == b || !active[nearest[i]] {
                refresh_row(i, n, &distance, &active, &mut nearest, &mut nearest_distance);
            }
        }
        refresh_row(a, n, &distance, &active, &mut nearest, &mut nearest_distance);
    }

    // 汇总并重编号：按首次出现时间排序，保证同一份录音每次跑出来的
    // 「说话人 1/2/3」稳定对应同一批人。
    let mut root = vec![0_usize; n];
    for i in 0..n {
        let mut node = i;
        while parent[node] != node {
            node = parent[node];
        }
        root[i] = node;
    }
    let mut order: Vec<usize> = Vec::new();
    for i in 0..n {
        if !order.contains(&root[i]) {
            order.push(root[i]);
        }
    }
    root.iter()
        .map(|r| order.iter().position(|x| x == r).unwrap_or(0) as u32)
        .collect()
}

fn refresh_row(
    i: usize,
    n: usize,
    distance: &[f32],
    active: &[bool],
    nearest: &mut [usize],
    nearest_distance: &mut [f32],
) {
    let mut best = f32::INFINITY;
    let mut best_index = usize::MAX;
    for j in 0..n {
        if !active[j] || j == i {
            continue;
        }
        let value = distance[i * n + j];
        if value < best {
            best = value;
            best_index = j;
        }
    }
    nearest[i] = best_index;
    nearest_distance[i] = best;
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

// ---------------------------------------------------------------------------
// sherpa 整段分离（对照用，产品不走）
// ---------------------------------------------------------------------------

fn run_sherpa(samples: &[f32], options: &Options) -> Result<Vec<Segment>> {
    let mut config = OfflineSpeakerDiarizationConfig::default();
    config.segmentation = OfflineSpeakerSegmentationModelConfig {
        pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
            model: Some(options.segmentation.to_string_lossy().to_string()),
            window_shift_ratio: 0.1,
        },
        num_threads: options.threads,
        debug: false,
        provider: Some("cpu".to_string()),
    };
    config.embedding = SpeakerEmbeddingExtractorConfig {
        model: Some(options.embedding.to_string_lossy().to_string()),
        num_threads: options.threads,
        debug: false,
        provider: Some("cpu".to_string()),
    };
    config.clustering = FastClusteringConfig {
        num_clusters: options.speakers.max(1).min(20) as i32,
        threshold: 0.5,
        compute_confidence: false,
    };
    // 0.1 秒：默认的 0.3 会把「嗯 / 对」这类附和直接丢掉，留下大片无标签段。
    config.min_duration_on = 0.1;
    config.min_duration_off = 0.3;

    let diarization = OfflineSpeakerDiarization::create(&config)
        .context("加载说话人分离模型失败（模型文件缺失或损坏？）")?;
    let result = diarization.process(samples).context("说话人分离失败")?;

    Ok(result
        .sort_by_start_time()
        .into_iter()
        .map(|segment| Segment {
            start: segment.start as f64,
            end: segment.end as f64,
            speaker: segment.speaker.max(0) as u32,
        })
        .collect())
}

/// 把分离结果贴到转写分段上：按时间重叠累计每位说话人的覆盖时长，取最长者。
///
/// 覆盖不足 `min(0.08s, 段长 * 8%)` 的段返回 `None` —— 不硬猜，界面显示「未知」。
/// 重叠说话暂不单独标记（先看主说话人），等真实使用中出现明显问题再加。
pub fn assign(pieces: &[(f64, f64, String)], labels: &[Segment]) -> Vec<Option<u32>> {
    pieces
        .iter()
        .map(|(start, end, _)| {
            let duration = (end - start).max(0.0);
            let mut coverage: std::collections::BTreeMap<u32, f64> =
                std::collections::BTreeMap::new();
            for label in labels {
                let overlap = overlap(*start, *end, label.start, label.end);
                if overlap > 0.0 {
                    *coverage.entry(label.speaker).or_default() += overlap;
                }
            }
            let total: f64 = coverage.values().sum();
            if total < 0.08_f64.min(duration * 0.08) {
                return None;
            }
            coverage
                .into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(speaker, _)| speaker)
        })
        .collect()
}

fn overlap(a_start: f64, a_end: f64, b_start: f64, b_end: f64) -> f64 {
    (a_end.min(b_end) - a_start.max(b_start)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: f64, speaker: u32) -> Segment {
        Segment {
            start,
            end,
            speaker,
        }
    }

    fn piece(start: f64, end: f64) -> (f64, f64, String) {
        (start, end, String::new())
    }

    /// 谁覆盖得多就归谁；第二说话人只占一小截时不抢。
    #[test]
    fn the_longest_overlap_wins() {
        let pieces = vec![(0.0, 10.0, "a".to_string())];
        let labels = vec![seg(0.0, 7.0, 0), seg(7.0, 10.0, 1)];
        assert_eq!(assign(&pieces, &labels), vec![Some(0)]);
    }

    /// 覆盖几乎为零的段不猜，返回 None（界面显示未知）。
    #[test]
    fn a_tiny_overlap_is_not_enough() {
        let pieces = vec![(10.0, 20.0, "a".to_string())];
        let labels = vec![seg(0.0, 10.05, 0)];
        assert_eq!(assign(&pieces, &labels), vec![None]);
    }

    /// 完全没有分离结果时全部为 None，而不是 panic。
    #[test]
    fn empty_labels_yield_all_unknown() {
        let pieces = vec![(0.0, 3.0, "a".to_string()), (3.0, 6.0, "b".to_string())];
        assert_eq!(assign(&pieces, &[]), vec![None, None]);
    }

    /// 窗口不超过 3 秒，长段被等分而不是留一堆碎片。
    #[test]
    fn windows_cover_long_pieces_evenly() {
        let windows = split_windows(&[piece(0.0, 30.0)]);
        assert_eq!(windows.len(), 10);
        assert!(windows
            .iter()
            .all(|(start, end)| (end - start - 3.0).abs() < 1e-6));
        assert!((windows[0].0 - 0.0).abs() < 1e-6);
        assert!((windows[9].1 - 30.0).abs() < 1e-6);
    }

    /// 超长会议自动放大窗口，窗口数不超过上限（距离矩阵别把内存吃爆）。
    #[test]
    fn very_long_meetings_grow_the_window() {
        // 1000 段 × 40 秒 = 11 小时语音；不放大窗口会切出 7000 个窗口
        let pieces: Vec<_> = (0..1000)
            .map(|index| piece(index as f64 * 40.0, index as f64 * 40.0 + 40.0))
            .collect();
        let windows = split_windows(&pieces);
        assert!(windows.len() <= MAX_WINDOWS, "窗口数 {}", windows.len());
        assert!(windows[0].1 - windows[0].0 > 6.0);
    }

    /// 太短的段直接跳过：不足以算声纹。
    #[test]
    fn short_pieces_are_skipped() {
        assert!(split_windows(&[piece(0.0, 0.2)]).is_empty());
        assert_eq!(split_windows(&[piece(0.0, 1.0)]).len(), 1);
    }

    /// 归一化后长度为 1；零向量不被除以 0。
    #[test]
    fn normalization_is_safe() {
        let mut vector = vec![3.0, 4.0];
        normalize(&mut vector);
        assert!((vector[0] - 0.6).abs() < 1e-6);
        let mut zero = vec![0.0, 0.0];
        normalize(&mut zero);
        assert_eq!(zero, vec![0.0, 0.0]);
    }

    /// 两个明显分开的簇要能被分开，且编号按首次出现顺序。
    #[test]
    fn cluster_separates_two_groups() {
        let mut vectors = Vec::new();
        for _ in 0..20 {
            vectors.push(vec![1.0, 0.0, 0.0]);
        }
        for _ in 0..20 {
            vectors.push(vec![0.0, 1.0, 0.0]);
        }
        let labels = cluster(&vectors, 2);
        assert!(labels[..20].iter().all(|x| *x == 0));
        assert!(labels[20..].iter().all(|x| *x == 1));
    }

    /// 只填 1 个人：所有窗口都是同一个说话人，不能编号成 0、1、2……
    #[test]
    fn a_single_speaker_labels_everything_zero() {
        let vectors = vec![vec![1.0, 0.0], vec![0.0, 1.0], vec![0.0, 1.0]];
        assert_eq!(cluster(&vectors, 1), vec![0, 0, 0]);
    }

    /// 人数比样本还多时不能 panic，每个样本各成一簇。
    #[test]
    fn cluster_handles_more_clusters_than_samples() {
        let vectors = vec![vec![1.0, 0.0], vec![0.0, 1.0]];
        let labels = cluster(&vectors, 5);
        assert_eq!(labels, vec![0, 1]);
    }

    /// 三个簇、每个簇内部有噪声，也要分得开。
    #[test]
    fn cluster_handles_noisy_groups() {
        let vectors = vec![
            vec![1.0, 0.0, 0.0],
            vec![0.98, 0.19, 0.0],
            vec![0.99, 0.0, 0.14],
            vec![0.0, 1.0, 0.0],
            vec![0.1, 0.99, 0.05],
            vec![0.0, 0.97, 0.24],
            vec![0.0, 0.0, 1.0],
            vec![0.12, 0.0, 0.99],
            vec![0.0, 0.15, 0.99],
        ];
        let labels = cluster(&vectors, 3);
        assert_eq!(labels[0], labels[1]);
        assert_eq!(labels[1], labels[2]);
        assert_eq!(labels[3], labels[4]);
        assert_ne!(labels[0], labels[3]);
        assert_ne!(labels[3], labels[6]);
        assert_ne!(labels[0], labels[6]);
    }
}
