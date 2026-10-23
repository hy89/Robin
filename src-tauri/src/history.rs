//! 会议历史：**会议目录是真相，SQLite 只是可重建的索引**。
//!
//! 每场会议是一个目录，里面放清单（`metadata.json`）、转写（`transcript.md`）、
//! 纪要（`summary.md`）和音频。用户会在资源管理器里搬动 / 删除目录，也会改
//! `storage_dir`，所以索引必须能从磁盘重建 —— 代价是启动时和每次写操作后扫一遍目录。
//!
//! 索引里额外存了一份转写全文，纯粹为了支持「搜正文」；它是派生数据，目录一变就重建。

use crate::asr;
use anyhow::{anyhow, Context, Result};
use chrono::{DateTime, Local};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// 随包分发的数据库位置，启动时注入。
static DB_PATH: OnceLock<PathBuf> = OnceLock::new();

const MANIFEST_FILE: &str = "metadata.json";
const TRANSCRIPT_FILE: &str = "transcript.md";
const SUMMARY_FILE: &str = "summary.md";
/// 旧纪要的归档目录（会议目录内）。`summary.md` 始终是「当前版本」，
/// 重新生成时把上一版挪到这里，用户可以在详情页里回看 / 导出。
const SUMMARIES_DIR: &str = "summaries";
/// M2 时期录完的音频文件名（那时还没有清单）。
const LEGACY_AUDIO_FILE: &str = "recording.wav";
/// 列表里预览用的正文字数。
const EXCERPT_CHARS: usize = 120;
/// 目录名长度上限（Windows 单段上限 255，留足余量给去重后缀）。
const MAX_FOLDER_CHARS: usize = 60;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meetings (
    directory       TEXT PRIMARY KEY,
    title           TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    created_ts      INTEGER NOT NULL DEFAULT 0,
    updated_at      TEXT NOT NULL,
    duration_secs   REAL NOT NULL DEFAULT 0,
    has_transcript  INTEGER NOT NULL DEFAULT 0,
    has_summary     INTEGER NOT NULL DEFAULT 0,
    imported        INTEGER NOT NULL DEFAULT 0,
    excerpt         TEXT NOT NULL DEFAULT '',
    transcript_text TEXT NOT NULL DEFAULT '',
    transcribed     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS meetings_created_ts ON meetings(created_ts DESC);
";

/// 索引结构版本，存在 `PRAGMA user_version` 里。
///
/// 索引是**可重建的派生数据**，所以结构变了直接删表重建，比写一串 ALTER 迁移干净：
/// 启动时的 reconcile 会把所有会议重新读回来。
///
/// ⚠️ 改了 `SCHEMA` 就必须把它 +1，否则老库不会触发重建。
/// v2 曾把一个 bug 带出去：当时用 `DELETE FROM` 而不是 `DROP TABLE`，
/// 结果版本号被写成了 2、表却还是缺 `imported` 列的旧结构，
/// 用户一启动就 `no such column: imported`。所以 v3 存在的唯一意义
/// 就是**让那些已经被写成 v2 的坏库再重建一次**。
///
/// v4：新增 `transcribed`（转写**是否执行过**），用来区分「没转过」和
/// 「转过了但这段录音里没人声」—— 以前两者都靠正文是否为空判断，会一起显示成「未转写」。
const SCHEMA_VERSION: i32 = 4;

pub fn set_db_path(path: PathBuf) {
    let _ = DB_PATH.set(path);
}

/// 时间戳（RFC3339 带时区、毫秒精度），清单里的 `created_at` / `updated_at` 都用它。
pub fn timestamp_at(now: DateTime<Local>) -> String {
    now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// 会议清单：目录里的 `metadata.json`，是这场会议的元数据真相。
///
/// `has_transcript` / `has_summary` 不存这里 —— 它们由文件是否存在于磁盘决定，
/// 存下来只会在写文件与写清单之间出岔子时撒谎。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingManifest {
    pub title: String,
    /// RFC3339，展示用。
    pub created_at: String,
    /// Unix 秒，排序用（RFC3339 字符串带时区偏移，直接比大小跨时区会错）。
    #[serde(default)]
    pub created_ts: i64,
    /// 内容版本号：每次写清单都刷新，索引靠比对它决定要不要重读转写。
    pub updated_at: String,
    #[serde(default)]
    pub duration_secs: f64,
    /// 目录内的音频文件名（`recording.wav` / `source.mp3`）。
    #[serde(default)]
    pub audio_file: Option<String>,
    /// 导入时的原始路径，仅作溯源展示。
    #[serde(default)]
    pub source_audio: Option<String>,
    /// 转写耗时（秒）。没转过写就是 `None`。
    #[serde(default)]
    pub transcribe_secs: Option<f64>,
    /// 生成纪要耗时（秒）。没生成过就是 `None`。
    #[serde(default)]
    pub summary_secs: Option<f64>,
    /// 转写**实际**使用的推理后端。现在恒为 `CPU`；老清单里可能还有
    /// `Vulkan` / `CUDA`（多引擎时代写的），读出来照原样显示，不猜。
    #[serde(default)]
    pub asr_backend: Option<String>,
    /// 实际跑推理的设备名，如 `NVIDIA GeForce GTX 1060`；CPU 后端没有设备名。
    #[serde(default)]
    pub asr_device: Option<String>,
}

/// 列表项。
#[derive(Debug, Clone, Serialize)]
pub struct MeetingSummary {
    pub directory: String,
    pub title: String,
    pub created_at: String,
    pub created_ts: i64,
    pub duration_secs: f64,
    /// 转写**是否执行过**（跑完并落了盘，哪怕一个字都没识别出来）。
    ///
    /// 与 `has_transcript` 刻意分开：没转过 / 被中断是 `transcribed = false`，
    /// 转完了但这段录音里没人声是 `transcribed = true` 且 `has_transcript = false`。
    pub transcribed: bool,
    /// 转写正文是否**非空**（列表预览、搜索用）。
    pub has_transcript: bool,
    pub has_summary: bool,
    /// 是导入的外部音频（而不是本应用录的）。
    pub imported: bool,
    /// 正文开头，列表预览与搜索命中提示用。
    pub excerpt: String,
}

/// 详情。
#[derive(Debug, Clone, Serialize)]
pub struct MeetingDetail {
    pub directory: String,
    pub title: String,
    pub created_at: String,
    pub created_ts: i64,
    pub duration_secs: f64,
    /// 转写是否执行过（哪怕没识别出任何文字）。
    pub transcribed: bool,
    pub has_summary: bool,
    pub audio_file: Option<String>,
    pub source_audio: Option<String>,
    /// 转写耗时（秒）。
    pub transcribe_secs: Option<f64>,
    /// 生成纪要耗时（秒）。
    pub summary_secs: Option<f64>,
    /// 转写实际使用的推理后端。现在是 `CPU`，老清单可能是 `Vulkan` / `CUDA`。
    pub asr_backend: Option<String>,
    /// 实际跑推理的设备名。
    pub asr_device: Option<String>,
    /// 结构化分段，界面直接渲染（不用再解 markdown）。
    pub segments: Vec<asr::Segment>,
    pub transcript_text: String,
    pub summary_markdown: String,
}

pub struct History {
    conn: Connection,
}

impl History {
    /// 打开（必要时创建）索引库。
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path).context("打开会议历史数据库失败")?;
        // journal_mode 会返回一行结果，得用 query_row 而不是 pragma_update。
        let _: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(Duration::from_millis(3000))?;
        // 版本对不上就**先删表再建**，顺序不能反：
        // 老表可能缺列（比如 v1 没有 `imported`），而 `CREATE TABLE IF NOT EXISTS`
        // 见到表已存在会直接跳过，`DELETE FROM` 又只清行不改结构 —— 缺列会一直留着，
        // 于是每次 SELECT 都报 `no such column`。索引是可重建的派生数据，删了不心疼。
        let version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version != SCHEMA_VERSION {
            conn.execute_batch("DROP TABLE IF EXISTS meetings")?;
            conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn })
    }

    /// 用启动时注入的路径打开。
    pub fn open_default() -> Result<Self> {
        let path = DB_PATH
            .get()
            .ok_or_else(|| anyhow!("会议历史数据库路径未初始化"))?;
        Self::open(path)
    }

    /// 扫描存储目录，把索引对齐到磁盘现状。
    ///
    /// - 有清单 → 按 `updated_at` 判断要不要重读转写
    /// - 没清单但有一段能解析的 `recording.wav` → M2 遗留目录，补写清单（迁移）
    /// - 其余（正在录音、目录坏了）→ 跳过
    ///
    /// **不会删除行**：磁盘暂时不可达（网络盘 / 移动盘 / 换过 `storage_dir`）
    /// 不该清空历史。行只在显式删除会议时才删。
    pub fn reconcile(&self, storage_root: &Path) -> Result<()> {
        if !storage_root.is_dir() {
            return Ok(());
        }
        let entries = std::fs::read_dir(storage_root)
            .with_context(|| format!("读取存储目录失败：{}", storage_root.display()))?;
        for entry in entries.flatten() {
            if !entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let directory = entry.path();
            let (manifest, adopted) = match read_manifest(&directory)? {
                Some(manifest) => (manifest, false),
                None => match adopt_legacy(&directory) {
                    Some(manifest) => (manifest, true),
                    None => continue,
                },
            };
            if adopted {
                write_manifest(&directory, &manifest)?;
            }
            self.upsert_if_stale(&directory, &manifest)?;
        }
        Ok(())
    }

    /// 只重新索引一个目录（写命令之后调用，省掉全量扫描）。
    pub fn index_directory(&self, directory: &Path) -> Result<()> {
        match read_manifest(directory)? {
            Some(manifest) => self.upsert(directory, &manifest),
            None => Ok(()),
        }
    }

    /// 列出会议，时间倒序；`query` 非空时按标题 + 正文过滤。
    ///
    /// 目录已经不在磁盘上的行会被过滤掉（但不删除）。
    pub fn list(&self, query: Option<&str>) -> Result<Vec<MeetingSummary>> {
        let pattern = query
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(|value| format!("%{}%", escape_like(value)));
        let mut statement = self.conn.prepare(
            "SELECT directory, title, created_at, created_ts, duration_secs,
                    has_transcript, has_summary, imported, excerpt, transcribed
             FROM meetings
             WHERE ?1 IS NULL
                OR title LIKE ?1 ESCAPE '\\'
                OR transcript_text LIKE ?1 ESCAPE '\\'
             ORDER BY created_ts DESC, directory DESC",
        )?;
        let rows = statement.query_map(params![pattern], |row| {
            Ok(MeetingSummary {
                directory: row.get(0)?,
                title: row.get(1)?,
                created_at: row.get(2)?,
                created_ts: row.get(3)?,
                duration_secs: row.get(4)?,
                has_transcript: row.get::<_, i64>(5)? != 0,
                has_summary: row.get::<_, i64>(6)? != 0,
                imported: row.get::<_, i64>(7)? != 0,
                excerpt: row.get(8)?,
                transcribed: row.get::<_, i64>(9)? != 0,
            })
        })?;
        let mut meetings = Vec::new();
        for row in rows {
            let meeting = row?;
            if Path::new(&meeting.directory).is_dir() {
                meetings.push(meeting);
            }
        }
        Ok(meetings)
    }

    /// 读一场会议的详情。
    pub fn get(&self, directory: &Path) -> Result<MeetingDetail> {
        if !directory.is_dir() {
            return Err(anyhow!("会议目录不存在：{}", directory.display()));
        }
        let manifest = read_manifest(directory)?
            .ok_or_else(|| anyhow!("会议缺少 metadata.json：{}", directory.display()))?;
        let transcript_markdown = read_text(&directory.join(TRANSCRIPT_FILE));
        let summary_markdown = read_text(&directory.join(SUMMARY_FILE));
        let segments = asr::parse_markdown(&transcript_markdown);
        let transcript_text = plain_text(&transcript_markdown, &segments);
        // 先算：下面会把 `manifest` 的字段移进结构体。
        let transcribed = was_transcribed(&manifest, &transcript_text);
        Ok(MeetingDetail {
            directory: key(directory),
            title: manifest.title,
            created_at: manifest.created_at,
            created_ts: manifest.created_ts,
            duration_secs: manifest.duration_secs,
            transcribed,
            has_summary: !summary_markdown.trim().is_empty(),
            audio_file: manifest.audio_file,
            source_audio: manifest.source_audio,
            transcribe_secs: manifest.transcribe_secs,
            summary_secs: manifest.summary_secs,
            asr_backend: manifest.asr_backend,
            asr_device: manifest.asr_device,
            segments,
            transcript_text,
            // 老文件可能带着开头空行（模型以前爱在正文前加两三个换行），
            // 详情页是 `<pre>`，会原样渲染成「纪要没顶格」。读的时候就抹掉。
            summary_markdown: summary_markdown.trim().to_string(),
        })
    }

    /// 改标题：写清单 + 更新索引行。
    pub fn rename(&self, directory: &Path, title: &str) -> Result<()> {
        let title = title.trim();
        if title.is_empty() {
            return Err(anyhow!("会议标题不能为空"));
        }
        let mut manifest = read_manifest(directory)?
            .ok_or_else(|| anyhow!("会议缺少 metadata.json：{}", directory.display()))?;
        manifest.title = title.to_string();
        manifest.updated_at = timestamp_at(Local::now());
        write_manifest(directory, &manifest)?;
        self.conn.execute(
            "UPDATE meetings SET title = ?1, updated_at = ?2 WHERE directory = ?3",
            params![manifest.title, manifest.updated_at, key(directory)],
        )?;
        Ok(())
    }

    /// 删除整场会议（目录 + 索引行）。
    ///
    /// 界面传进来的路径不可信，所以要求：必须是 `storage_root` 的**直接子目录**，
    /// 且本身不是符号链接。canonicalize 会把两侧都变成同一种形态（Windows 下带
    /// `\\?\` 前缀），比较才可靠。
    pub fn remove(&self, storage_root: &Path, directory: &Path) -> Result<()> {
        let root = storage_root
            .canonicalize()
            .with_context(|| format!("存储目录不存在：{}", storage_root.display()))?;
        let metadata = std::fs::symlink_metadata(directory)
            .with_context(|| format!("会议目录不存在：{}", directory.display()))?;
        if metadata.file_type().is_symlink() {
            return Err(anyhow!("拒绝删除符号链接：{}", directory.display()));
        }
        let target = directory
            .canonicalize()
            .with_context(|| format!("会议目录不存在：{}", directory.display()))?;
        if target == root || target.parent() != Some(root.as_path()) {
            return Err(anyhow!(
                "拒绝删除存储目录之外的路径：{}",
                directory.display()
            ));
        }
        std::fs::remove_dir_all(&target)
            .with_context(|| format!("删除会议目录失败：{}", target.display()))?;
        // 用调用方给的形态做 key：索引里存的就是这个形态（canonicalize 在 Windows 上
        // 会加 `\\?\` 前缀，拿它去删就匹配不上了）。
        self.conn
            .execute("DELETE FROM meetings WHERE directory = ?1", params![key(directory)])?;
        Ok(())
    }

    /// 索引行与清单版本一致时跳过，避免每次 reconcile 都重读全部转写。
    fn upsert_if_stale(&self, directory: &Path, manifest: &MeetingManifest) -> Result<()> {
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT updated_at FROM meetings WHERE directory = ?1",
                params![key(directory)],
                |row| row.get(0),
            )
            .optional()?;
        if existing.as_deref() == Some(manifest.updated_at.as_str()) {
            return Ok(());
        }
        self.upsert(directory, manifest)
    }

    fn upsert(&self, directory: &Path, manifest: &MeetingManifest) -> Result<()> {
        let transcript_markdown = read_text(&directory.join(TRANSCRIPT_FILE));
        let segments = asr::parse_markdown(&transcript_markdown);
        let transcript_text = plain_text(&transcript_markdown, &segments);
        // 先算出来：`transcript_text` 下面会被移进 params。
        let transcribed = was_transcribed(manifest, &transcript_text);
        self.conn.execute(
            "INSERT INTO meetings
                (directory, title, created_at, created_ts, updated_at, duration_secs,
                 has_transcript, has_summary, imported, excerpt, transcript_text, transcribed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(directory) DO UPDATE SET
                title = excluded.title,
                created_at = excluded.created_at,
                created_ts = excluded.created_ts,
                updated_at = excluded.updated_at,
                duration_secs = excluded.duration_secs,
                has_transcript = excluded.has_transcript,
                has_summary = excluded.has_summary,
                imported = excluded.imported,
                excerpt = excluded.excerpt,
                transcript_text = excluded.transcript_text,
                transcribed = excluded.transcribed",
            params![
                key(directory),
                manifest.title,
                manifest.created_at,
                manifest.created_ts,
                manifest.updated_at,
                manifest.duration_secs,
                i64::from(!transcript_text.trim().is_empty()),
                i64::from(has_summary(directory)),
                i64::from(manifest.source_audio.is_some()),
                excerpt(&transcript_text),
                transcript_text,
                i64::from(transcribed),
            ],
        )?;
        Ok(())
    }
}

/// 索引 / 清单里用的目录标识：直接用展示形态，界面原样回传。
fn key(directory: &Path) -> String {
    directory.display().to_string()
}

fn read_text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// 这场会议的转写**是否执行过**。
///
/// 主判据是清单里的 `transcribe_secs` —— `persist_transcript` 无论有没有识别出文字
/// 都会写它，而被中断则根本走不到那一步。
///
/// 但老版本（2026-10-15 之前）的清单里没有这个字段，那时转写过的会议会有正文却没有耗时。
/// 所以「正文非空」也算执行过，否则升级后老会议会集体变成「未转写」。
fn was_transcribed(manifest: &MeetingManifest, transcript_text: &str) -> bool {
    manifest.transcribe_secs.is_some() || !transcript_text.trim().is_empty()
}

/// 这场会议有没有纪要。
///
/// 判据是「`summary.md` 存在**且内容非空**」—— 列表和详情必须用同一个口径。
/// 之前列表看「文件在不在」、详情看「内容空不空」，一旦磁盘上留下一个空的
/// `summary.md`（模型返回空正文就会这样），列表会亮出「纪要」标签、
/// 点进去却什么都没有。
fn has_summary(directory: &Path) -> bool {
    !read_text(&directory.join(SUMMARY_FILE)).trim().is_empty()
}

/// 转写正文的「mac 风格」拆行：每条是 `(头部, 正文)`。
///
/// 头部形如 `[00:01:12] 说话人 1：`，没做说话人分离时只留 `[00:01:12] `。
/// 时间只到秒 —— 毫秒在阅读、粘贴、导出时都是噪音。
/// 复制全文、Markdown 导出、Word 导出共用这一份，格式不会走偏。
pub fn transcript_entries(segments: &[asr::Segment]) -> Vec<(String, String)> {
    segments
        .iter()
        .map(|segment| {
            let time = segment
                .range
                .split("-->")
                .next()
                .unwrap_or("")
                .trim()
                .split('.')
                .next()
                .unwrap_or("")
                .to_string();
            let head = match segment.speaker {
                Some(speaker) => format!("[{time}] 说话人 {speaker}："),
                None => format!("[{time}] "),
            };
            // 正文里的换行会把「一行一段」撑破。中文之间直接接上，
            // 英文单词之间才补空格，否则会出现「脚本配 置」这种怪空格。
            let body = flatten(&segment.text);
            (head, body)
        })
        .collect()
}

/// 把多行正文压成一行：中文直接相连，英文单词之间补一个空格。
fn flatten(text: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    for character in text.chars() {
        if character == '\n' || character == '\r' {
            let previous = out.last().copied();
            let needs_space = previous.is_some_and(|value| value.is_ascii_alphanumeric());
            if needs_space {
                out.push(' ');
            }
            continue;
        }
        out.push(character);
    }
    out.into_iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

impl MeetingDetail {
    /// 复制到剪贴板用的纯文本：一行一段，中间不空行。
    pub fn transcript_plain(&self) -> String {
        if self.segments.is_empty() {
            return self.transcript_text.trim().to_string();
        }
        transcript_entries(&self.segments)
            .into_iter()
            .map(|(head, body)| format!("{head}{body}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 导出用的段落：每段一条，导出时再决定段间空不空行。
    pub fn transcript_blocks(&self) -> Vec<String> {
        transcript_entries(&self.segments)
            .into_iter()
            .map(|(head, body)| format!("{head}{body}"))
            .collect()
    }
}

/// 把转写 markdown 变成纯文本；解析不出分段时退回原文。
fn plain_text(markdown: &str, segments: &[asr::Segment]) -> String {
    if segments.is_empty() {
        markdown.trim().to_string()
    } else {
        segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// 列表预览用的开头若干字（换行压成空格）。
fn excerpt(text: &str) -> String {
    let flattened = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flattened.chars().count() <= EXCERPT_CHARS {
        return flattened;
    }
    let head: String = flattened.chars().take(EXCERPT_CHARS).collect();
    format!("{head}…")
}

/// LIKE 通配符转义（配合 SQL 里的 `ESCAPE '\'`）。
fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// 读清单；不存在或已损坏都返回 `None`（reconcile 会重新推导）。
pub fn read_manifest(directory: &Path) -> Result<Option<MeetingManifest>> {
    let path = directory.join(MANIFEST_FILE);
    if !path.is_file() {
        return Ok(None);
    }
    match serde_json::from_str(&std::fs::read_to_string(&path)?) {
        Ok(manifest) => Ok(Some(manifest)),
        Err(_) => Ok(None),
    }
}

/// 原子写清单：先写 `.tmp` 再 rename，避免崩在中间留下半个 JSON。
pub fn write_manifest(directory: &Path, manifest: &MeetingManifest) -> Result<()> {
    std::fs::create_dir_all(directory)?;
    let target = directory.join(MANIFEST_FILE);
    let staging = directory.join(format!("{MANIFEST_FILE}.tmp"));
    std::fs::write(&staging, serde_json::to_string_pretty(manifest)?)?;
    std::fs::rename(&staging, &target).context("写入 metadata.json 失败")?;
    Ok(())
}

/// 把一次转写落盘：先写 `transcript.md`，再刷新清单的 `updated_at`。
///
/// 顺序不能反 —— 索引是看到 `updated_at` 变了才去重读转写的，
/// 先写清单会让索引读到上一版正文。
///
/// `run` 记录这次实际用的后端与耗时，一起写进清单：设置里填的是 `auto`，
/// 光看配置说不出「这次到底跑在 CPU 还是显卡上」，而用户要的正是这个。
pub fn persist_transcript(
    directory: &Path,
    transcript: &asr::Transcript,
    run: &asr::RunInfo,
) -> Result<()> {
    std::fs::write(directory.join(TRANSCRIPT_FILE), &transcript.markdown)
        .context("写入 transcript.md 失败")?;
    let mut manifest = read_manifest(directory)?
        .ok_or_else(|| anyhow!("会议缺少 metadata.json：{}", directory.display()))?;
    manifest.updated_at = timestamp_at(Local::now());
    // 录音的时长由采集侧给出（更准）；导入的音频只能靠转写末段时间戳估。
    if manifest.duration_secs <= 0.0 {
        if let Some(seconds) = transcript.duration_secs {
            manifest.duration_secs = seconds;
        }
    }
    manifest.transcribe_secs = Some(run.secs);
    manifest.asr_backend = Some(run.backend.label().to_string());
    manifest.asr_device = run.device.clone();
    write_manifest(directory, &manifest)
}

/// 把一次纪要落盘：先写 `summary.md`，再刷新清单的 `updated_at`。
///
/// 顺序和 `persist_transcript` 同理：索引看到 `updated_at` 变了才去重读文件。
/// 只覆盖 `summary_secs`，转写那几项保持原样 —— 重新生成纪要不该抹掉转写记录。
pub fn write_summary(directory: &Path, markdown: &str, summary_secs: Option<f64>) -> Result<()> {
    // 先归档上一版再覆盖。归档失败要**中断**：宁可这次生成报错，
    // 也不能在用户不知情的情况下把唯一一份旧纪要冲掉。
    archive_current_summary(directory)?;
    // 落盘前统一去掉首尾空白：模型经常在正文前带两三个空行，
    // 详情页是 `<pre>`，会原样显示成「纪要没顶格」。
    std::fs::write(directory.join(SUMMARY_FILE), markdown.trim())
        .context("写入 summary.md 失败")?;
    let mut manifest = read_manifest(directory)?
        .ok_or_else(|| anyhow!("会议缺少 metadata.json：{}", directory.display()))?;
    manifest.updated_at = timestamp_at(Local::now());
    if let Some(seconds) = summary_secs {
        manifest.summary_secs = Some(seconds);
    }
    write_manifest(directory, &manifest)
}

/// 一个历史纪要版本。文件始终在会议目录的 `summaries/` 下。
#[derive(Debug, Clone, Serialize)]
pub struct SummaryVersion {
    /// 文件名（相对 `summaries/`），例如 `2026-10-22 10-31-05.md`。
    pub file: String,
    /// 归档时间，给界面显示用（来自文件名）。
    pub created_at: String,
    /// 正文字符数（去首尾空白）。
    pub chars: usize,
}

/// 把当前 `summary.md` 挪进 `summaries/`。
///
/// 文件名用文件的**修改时间**（也就是那一版写下去的时刻），而不是「现在」——
/// 否则用户半年后重新生成，旧版本会被标成今天。同一秒内的第二次归档加 `-2`。
fn archive_current_summary(directory: &Path) -> Result<()> {
    let current = directory.join(SUMMARY_FILE);
    let Ok(text) = std::fs::read_to_string(&current) else {
        // 没有旧纪要（第一次生成），什么都不用做。
        return Ok(());
    };
    if text.trim().is_empty() {
        return Ok(());
    }

    let folder = directory.join(SUMMARIES_DIR);
    std::fs::create_dir_all(&folder)
        .with_context(|| format!("创建纪要归档目录失败：{}", folder.display()))?;

    let written_at = std::fs::metadata(&current)
        .and_then(|meta| meta.modified())
        .map(DateTime::<Local>::from)
        .unwrap_or_else(|_| Local::now());
    let base = written_at.format("%Y-%m-%d %H-%M-%S").to_string();

    let mut name = format!("{base}.md");
    let mut suffix = 2;
    while folder.join(&name).exists() {
        name = format!("{base}-{suffix}.md");
        suffix += 1;
    }

    std::fs::rename(&current, folder.join(&name))
        .with_context(|| format!("归档旧纪要失败：{}", current.display()))?;
    Ok(())
}

/// 列出历史版本，最新的在前。空文件不算版本。
pub fn list_summary_versions(directory: &Path) -> Result<Vec<SummaryVersion>> {
    let folder = directory.join(SUMMARIES_DIR);
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Ok(Vec::new());
    };

    let mut versions = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_markdown = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
        if !is_markdown {
            continue;
        }
        let Some(name) = path.file_name().map(|name| name.to_string_lossy().to_string()) else {
            continue;
        };
        let chars = std::fs::read_to_string(&path)
            .map(|text| text.trim().chars().count())
            .unwrap_or(0);
        // 空文件不算一版：用户可能手工清空过，列出来只会让人以为还有内容。
        if chars == 0 {
            continue;
        }
        versions.push(SummaryVersion {
            created_at: version_time(&name),
            file: name,
            chars,
        });
    }

    // 时间倒序；同一秒的 `-2` / `-3` 排在基础名之前（文件名更长）。
    versions.sort_by(|a, b| (&b.created_at, &b.file).cmp(&(&a.created_at, &a.file)));
    Ok(versions)
}

/// 读某一版历史纪要的正文。
pub fn read_summary_version(directory: &Path, file: &str) -> Result<String> {
    let path = version_path(directory, file)?;
    std::fs::read_to_string(&path)
        .with_context(|| format!("读取历史纪要失败：{}", path.display()))
}

/// 删掉某一版历史纪要（不动当前 `summary.md`）。
pub fn delete_summary_version(directory: &Path, file: &str) -> Result<()> {
    let path = version_path(directory, file)?;
    std::fs::remove_file(&path)
        .with_context(|| format!("删除历史纪要失败：{}", path.display()))
}

/// 校验版本文件名并拼出真实路径。
///
/// 文件名来自前端，必须挡住 `..` 与路径分隔符 —— 否则一个 `../../metadata.json`
/// 就能把「查看历史版本」变成任意文件读取。
fn version_path(directory: &Path, file: &str) -> Result<PathBuf> {
    let valid = !file.is_empty()
        && !file.contains('/')
        && !file.contains('\\')
        && !file.contains("..")
        && file.to_ascii_lowercase().ends_with(".md");
    if !valid {
        return Err(anyhow!("非法的纪要版本名：{file}"));
    }
    let path = directory.join(SUMMARIES_DIR).join(file);
    if !path.is_file() {
        return Err(anyhow!("历史纪要不存在：{file}"));
    }
    Ok(path)
}

/// `2026-10-22 10-31-05.md` → `2026-10-22 10:31:05`。
fn version_time(file: &str) -> String {
    let stem = file.trim_end_matches(".md");
    // 去掉同名冲突后缀 `-2`、`-3`：时间部分固定 19 个字符。
    let stem = if stem.len() > 19 { &stem[..19] } else { stem };
    match stem.split_once(' ') {
        Some((date, time)) => format!("{date} {}", time.replace('-', ":")),
        None => stem.to_string(),
    }
}

/// 导出件里的元信息行（标签 + 值）。
///
/// Markdown 与 Word 两种格式共用这一份，不会出现「Markdown 导出了这项、Word 没导出」。
pub fn export_meta(detail: &MeetingDetail) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        (
            "时间",
            detail.created_at.clone(),
        ),
        (
            "时长",
            format_duration(detail.duration_secs),
        ),
        (
            "来源",
            if detail.source_audio.is_some() {
                "导入的音频".to_string()
            } else {
                "本应用录制".to_string()
            },
        ),
    ];
    if let Some(source) = &detail.source_audio {
        rows.push(("原始文件", source.clone()));
    }
    if let Some(secs) = detail.transcribe_secs {
        rows.push(("转写耗时", format_secs(secs)));
    }
    if let Some(secs) = detail.summary_secs {
        rows.push(("纪要耗时", format_secs(secs)));
    }
    rows
}

/// 把一场会议导成 Markdown：标题 + 元信息 + 纪要 + 转写全文。
///
/// 没生成纪要就不写那一节 —— 导出件里留个「## 会议纪要 / 无」只是噪音。
pub fn export_markdown(detail: &MeetingDetail) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n", detail.title));
    for (label, value) in export_meta(detail) {
        out.push_str(&format!("- {label}：{value}\n"));
    }
    out.push('\n');

    if !detail.summary_markdown.trim().is_empty() {
        out.push_str("## 会议纪要\n\n");
        out.push_str(detail.summary_markdown.trim());
        out.push_str("\n\n");
    }

    if !detail.segments.is_empty() {
        out.push_str("## 转写全文\n\n");
        for block in detail.transcript_blocks() {
            out.push_str(&block);
            out.push_str("\n\n");
        }
    } else if !detail.transcript_text.trim().is_empty() {
        out.push_str("## 转写全文\n\n");
        out.push_str(detail.transcript_text.trim());
        out.push('\n');
    }
    out
}

/// 秒 → `MM:SS`，超过一小时给 `H:MM:SS`（和界面上的写法一致）。
fn format_duration(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

/// 秒 → `21.1 秒`；超过一分钟给 `1 分 05 秒`。导出件里的耗时展示用它。
fn format_secs(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    if seconds < 60.0 {
        return format!("{seconds:.1} 秒");
    }
    let total = seconds.round() as u64;
    format!("{} 分 {:02} 秒", total / 60, total % 60)
}

/// M2 遗留目录迁移：有录完的 `recording.wav` 但没有清单。
/// 用 wav 头算时长，能解析出正数时长才算「录完的会议」；
/// 正在录音的文件头长度字段还是占位值，解析出来是 0，自然被跳过。
fn adopt_legacy(directory: &Path) -> Option<MeetingManifest> {
    let duration_secs = wav_duration_secs(&directory.join(LEGACY_AUDIO_FILE))?;
    if duration_secs <= 0.0 {
        return None;
    }
    let created = folder_created_at(directory);
    Some(MeetingManifest {
        title: folder_name(directory),
        created_at: timestamp_at(created),
        created_ts: created.timestamp(),
        updated_at: timestamp_at(Local::now()),
        duration_secs,
        audio_file: Some(LEGACY_AUDIO_FILE.into()),
        source_audio: None,
        // M2 时期还没记耗时，迁移出来的清单这几项一律为空。
        transcribe_secs: None,
        summary_secs: None,
        asr_backend: None,
        asr_device: None,
    })
}

/// 目录名（录音用时间戳命名，正好可读）。
pub fn folder_name(directory: &Path) -> String {
    directory
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "会议".into())
}

/// 推断会议的创建时刻：目录名是录音时的时间戳就用它，否则退回目录修改时间。
pub fn folder_created_at(directory: &Path) -> DateTime<Local> {
    folder_timestamp(directory, &folder_name(directory))
}

/// 目录名是录音时的时间戳时用它，否则退回目录的修改时间。
fn folder_timestamp(directory: &Path, name: &str) -> DateTime<Local> {
    if let Some(naive) = chrono::NaiveDateTime::parse_from_str(name, "%Y-%m-%d %H-%M").ok() {
        if let Some(aware) = naive.and_local_timezone(Local).single() {
            return aware;
        }
    }
    std::fs::metadata(directory)
        .and_then(|metadata| metadata.modified())
        .map(DateTime::<Local>::from)
        .unwrap_or_else(|_| Local::now())
}

/// 只读 wav 头算时长（不扫数据），失败返回 `None`。
fn wav_duration_secs(path: &Path) -> Option<f64> {
    let reader = hound::WavReader::open(path).ok()?;
    let spec = reader.spec();
    if spec.sample_rate == 0 || spec.channels == 0 {
        return None;
    }
    let frames = reader.len() as f64 / f64::from(spec.channels);
    Some(frames / f64::from(spec.sample_rate))
}

/// 把任意字符串变成安全的目录名：替换 Windows 非法字符、压缩空白、限长。
pub fn sanitize_folder_name(name: &str) -> String {
    const ILLEGAL: [char; 9] = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let replaced: String = name
        .chars()
        .map(|ch| {
            if ILLEGAL.contains(&ch) || (ch as u32) < 0x20 {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let mut cleaned = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    // Windows 不允许目录名以点或空格结尾
    cleaned = cleaned
        .trim_matches(|ch: char| ch == '.' || ch == ' ')
        .to_string();
    if cleaned.chars().count() > MAX_FOLDER_CHARS {
        cleaned = cleaned.chars().take(MAX_FOLDER_CHARS).collect();
        cleaned = cleaned.trim_end().to_string();
    }
    if cleaned.is_empty() {
        "会议".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::path::PathBuf;

    fn segment(index: &str, speaker: Option<u32>, text: &str) -> asr::Segment {
        asr::Segment {
            index: index.into(),
            range: "01:02:03.450 --> 01:02:09.000".into(),
            text: text.into(),
            speaker,
        }
    }

    /// 复制 / 导出的统一格式：`[时:分:秒] 说话人 N：正文`，毫秒要抹掉。
    #[test]
    fn transcript_entries_use_second_precision_and_speaker_labels() {
        let segments = vec![segment("1", Some(2), "大家好"), segment("2", None, "嗯")];
        let entries = transcript_entries(&segments);
        assert_eq!(entries[0].0, "[01:02:03] 说话人 2：");
        assert_eq!(entries[0].1, "大家好");
        // 没做分离时不留「说话人」字样，只留时间
        assert_eq!(entries[1].0, "[01:02:03] ");
        assert_eq!(entries[1].1, "嗯");
    }

    /// 正文里的换行会撑破「一行一段」：中文直接接上，英文补空格。
    #[test]
    fn transcript_entries_flatten_line_breaks() {
        let entries = transcript_entries(&[segment("1", None, "第一行
第二行  ")]);
        assert_eq!(entries[0].1, "第一行第二行");
        let entries = transcript_entries(&[segment("1", None, "hello
world")]);
        assert_eq!(entries[0].1, "hello world");
    }

    /// v1 时期的建表语句：**没有 `imported` 列**。用来复现老库升级的坑。
    const LEGACY_V1_SCHEMA: &str = "
CREATE TABLE meetings (
    directory TEXT PRIMARY KEY, title TEXT NOT NULL, created_at TEXT NOT NULL,
    created_ts INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL,
    duration_secs REAL NOT NULL DEFAULT 0, has_transcript INTEGER NOT NULL DEFAULT 0,
    has_summary INTEGER NOT NULL DEFAULT 0, excerpt TEXT NOT NULL DEFAULT '',
    transcript_text TEXT NOT NULL DEFAULT '');
INSERT INTO meetings (directory, title, created_at, updated_at)
    VALUES ('C:/旧/会议', '旧会议', '2026-01-01T00:00:00.000+08:00', 'v1');
";

    struct Fixture {
        _tmp: tempfile::TempDir,
        history: History,
        storage: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let storage = tmp.path().join("Meetings");
            std::fs::create_dir_all(&storage).unwrap();
            let history = History::open(&tmp.path().join("history.db")).unwrap();
            Self {
                _tmp: tmp,
                history,
                storage,
            }
        }

        /// 造一场会议：写清单，可选写转写。
        fn meeting(&self, name: &str, title: &str, created_ts: i64, transcript: Option<&str>) -> PathBuf {
            let directory = self.storage.join(name);
            std::fs::create_dir_all(&directory).unwrap();
            let created = Local.timestamp_opt(created_ts, 0).unwrap();
            let manifest = MeetingManifest {
                title: title.into(),
                created_at: timestamp_at(created),
                created_ts,
                updated_at: timestamp_at(created),
                duration_secs: 42.5,
                audio_file: Some("recording.wav".into()),
                source_audio: None,
                transcribe_secs: None,
                summary_secs: None,
                asr_backend: None,
                asr_device: None,
            };
            write_manifest(&directory, &manifest).unwrap();
            if let Some(text) = transcript {
                std::fs::write(directory.join(TRANSCRIPT_FILE), text).unwrap();
            }
            directory
        }

        fn touch_manifest(&self, directory: &Path, title: &str) {
            let mut manifest = read_manifest(directory).unwrap().unwrap();
            manifest.title = title.into();
            manifest.updated_at = timestamp_at(Local::now());
            write_manifest(directory, &manifest).unwrap();
        }

        /// 把一场会议标记成「导入的外部音频」。
        fn mark_imported(&self, directory: &Path) {
            let mut manifest = read_manifest(directory).unwrap().unwrap();
            manifest.source_audio = Some("C:/下载/外部录音.m4a".into());
            manifest.updated_at = timestamp_at(Local::now());
            write_manifest(directory, &manifest).unwrap();
        }
    }

    fn write_wav(path: &Path, seconds: f32) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for _ in 0..(48_000.0 * seconds) as u32 {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn manifest_roundtrips_through_disk_without_leaving_a_tmp_file() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = MeetingManifest {
            title: "周会".into(),
            created_at: "2026-10-13T17:32:04.123+08:00".into(),
            created_ts: 1_760_000_000,
            updated_at: "2026-10-13T18:05:11.902+08:00".into(),
            duration_secs: 1234.5,
            audio_file: Some("source.mp3".into()),
            source_audio: Some("C:/下载/周会.mp3".into()),
            transcribe_secs: Some(21.1),
            summary_secs: Some(8.3),
            asr_backend: Some("Vulkan".into()),
            asr_device: Some("NVIDIA GeForce GTX 1060".into()),
        };
        write_manifest(tmp.path(), &manifest).unwrap();

        let restored = read_manifest(tmp.path()).unwrap().unwrap();
        assert_eq!(restored.title, "周会");
        assert_eq!(restored.duration_secs, 1234.5);
        assert_eq!(restored.audio_file.as_deref(), Some("source.mp3"));
        assert_eq!(restored.created_ts, 1_760_000_000);
        // 耗时与后端也要能过 JSON 往返，否则详情页刷新一次就丢。
        assert_eq!(restored.transcribe_secs, Some(21.1));
        assert_eq!(restored.summary_secs, Some(8.3));
        assert_eq!(restored.asr_backend.as_deref(), Some("Vulkan"));
        assert_eq!(
            restored.asr_device.as_deref(),
            Some("NVIDIA GeForce GTX 1060")
        );
        assert!(!tmp.path().join("metadata.json.tmp").exists());
    }

    #[test]
    fn a_legacy_manifest_without_timing_still_loads() {
        // 老版本的 metadata.json 里没有这几项，必须能读出来而不是解析失败
        // （解析失败会被当成「没有清单」，整场会议从历史里消失）。
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join(MANIFEST_FILE),
            r#"{"title":"旧会议","created_at":"2026-10-01T09:00:00.000+08:00",
                "created_ts":1759270800,"updated_at":"2026-10-01T09:00:00.000+08:00",
                "duration_secs":3.0,"audio_file":"recording.wav"}"#,
        )
        .unwrap();

        let restored = read_manifest(tmp.path()).unwrap().unwrap();
        assert_eq!(restored.title, "旧会议");
        assert_eq!(restored.transcribe_secs, None);
        assert_eq!(restored.summary_secs, None);
        assert_eq!(restored.asr_backend, None);
        assert_eq!(restored.asr_device, None);
    }

    #[test]
    fn read_manifest_treats_a_corrupt_file_as_absent() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(MANIFEST_FILE), "{ 这不是 JSON").unwrap();
        assert!(read_manifest(tmp.path()).unwrap().is_none());
    }

    #[test]
    fn sanitize_folder_name_strips_characters_windows_rejects() {
        assert_eq!(sanitize_folder_name("季度: 复盘/评审?"), "季度 复盘 评审");
        assert_eq!(sanitize_folder_name("a<b>c|d\"e\\f*g"), "a b c d e f g");
        assert_eq!(sanitize_folder_name("多   余    空白"), "多 余 空白");
    }

    #[test]
    fn sanitize_folder_name_truncates_and_falls_back() {
        let long = "会".repeat(120);
        assert_eq!(sanitize_folder_name(&long).chars().count(), MAX_FOLDER_CHARS);
        assert_eq!(sanitize_folder_name("   "), "会议");
        assert_eq!(sanitize_folder_name("..."), "会议");
    }

    #[test]
    fn reconcile_indexes_a_meeting_directory() {
        let fixture = Fixture::new();
        fixture.meeting("2026-10-13 17-32", "2026-10-13 17:32", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n大家好\n\n"));

        fixture.history.reconcile(&fixture.storage).unwrap();

        let meetings = fixture.history.list(None).unwrap();
        assert_eq!(meetings.len(), 1);
        assert_eq!(meetings[0].title, "2026-10-13 17:32");
        assert!(meetings[0].has_transcript);
        assert!(!meetings[0].has_summary);
        assert_eq!(meetings[0].excerpt, "大家好");
    }

    #[test]
    fn reconcile_adopts_a_legacy_recording_that_has_no_manifest() {
        let fixture = Fixture::new();
        let directory = fixture.storage.join("2026-10-01 09-00");
        std::fs::create_dir_all(&directory).unwrap();
        write_wav(&directory.join(LEGACY_AUDIO_FILE), 3.0);
        std::fs::write(directory.join(TRANSCRIPT_FILE), "**1 · 00:00:01.000 --> 00:00:02.000**\n旧会议\n\n").unwrap();

        fixture.history.reconcile(&fixture.storage).unwrap();

        // 迁移会补写清单，之后就是普通会议了
        let manifest = read_manifest(&directory).unwrap().unwrap();
        assert_eq!(manifest.title, "2026-10-01 09-00");
        assert_eq!(manifest.audio_file.as_deref(), Some(LEGACY_AUDIO_FILE));
        assert!((manifest.duration_secs - 3.0).abs() < 0.01);
        // 目录名是时间戳，应当被解析成创建时间而不是目录 mtime
        assert_eq!(manifest.created_at, timestamp_at(Local.with_ymd_and_hms(2026, 10, 1, 9, 0, 0).unwrap()));

        let meetings = fixture.history.list(None).unwrap();
        assert_eq!(meetings.len(), 1);
        assert_eq!(meetings[0].excerpt, "旧会议");
    }

    #[test]
    fn reconcile_skips_a_recording_that_was_never_finished() {
        let fixture = Fixture::new();
        let directory = fixture.storage.join("2026-10-13 18-00");
        std::fs::create_dir_all(&directory).unwrap();
        // 空文件：录音中途崩溃留下的残缺 wav
        std::fs::write(directory.join(LEGACY_AUDIO_FILE), b"").unwrap();

        fixture.history.reconcile(&fixture.storage).unwrap();

        assert!(read_manifest(&directory).unwrap().is_none());
        assert!(fixture.history.list(None).unwrap().is_empty());
    }

    #[test]
    fn reconcile_refreshes_rows_whose_manifest_changed() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "旧标题", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n旧正文\n\n"));
        fixture.history.reconcile(&fixture.storage).unwrap();

        fixture.touch_manifest(&directory, "新标题");
        std::fs::write(directory.join(TRANSCRIPT_FILE), "**1 · 00:00:01.000 --> 00:00:02.000**\n新正文\n\n").unwrap();
        fixture.history.reconcile(&fixture.storage).unwrap();

        let meetings = fixture.history.list(None).unwrap();
        assert_eq!(meetings.len(), 1);
        assert_eq!(meetings[0].title, "新标题");
        assert_eq!(meetings[0].excerpt, "新正文");
    }

    #[test]
    fn reconcile_keeps_rows_when_the_directory_disappears() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "被外部删掉的会议", 1_760_000_000, None);
        fixture.history.reconcile(&fixture.storage).unwrap();

        // 模拟用户在网络盘掉线时刷新：目录暂时读不到
        std::fs::remove_dir_all(&directory).unwrap();
        fixture.history.reconcile(&fixture.storage).unwrap();

        // 列表里看不到，但行还在 —— 盘回来就能重新显示
        assert!(fixture.history.list(None).unwrap().is_empty());
        let rows: i64 = fixture
            .history
            .conn
            .query_row("SELECT COUNT(*) FROM meetings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn list_returns_newest_first() {
        let fixture = Fixture::new();
        fixture.meeting("old", "早", 1_700_000_000, None);
        fixture.meeting("new", "晚", 1_760_000_000, None);
        fixture.history.reconcile(&fixture.storage).unwrap();

        let titles: Vec<String> = fixture
            .history
            .list(None)
            .unwrap()
            .into_iter()
            .map(|meeting| meeting.title)
            .collect();
        assert_eq!(titles, vec!["晚", "早"]);
    }

    #[test]
    fn list_filters_by_title_and_by_transcript_body() {
        let fixture = Fixture::new();
        fixture.meeting("a", "季度复盘", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n讨论了预算\n\n"));
        fixture.meeting("b", "周会", 1_750_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n排期与人力\n\n"));
        fixture.history.reconcile(&fixture.storage).unwrap();

        let by_title = fixture.history.list(Some("季度")).unwrap();
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].title, "季度复盘");

        // 关键词只出现在正文里，靠索引里的全文命中
        let by_body = fixture.history.list(Some("排期")).unwrap();
        assert_eq!(by_body.len(), 1);
        assert_eq!(by_body[0].title, "周会");

        assert!(fixture.history.list(Some("不存在的东西")).unwrap().is_empty());
        assert_eq!(fixture.history.list(Some("   ")).unwrap().len(), 2);
    }

    #[test]
    fn list_does_not_treat_like_wildcards_as_patterns() {
        let fixture = Fixture::new();
        fixture.meeting("a", "百分之百", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n达成 100% 目标\n\n"));
        fixture.meeting("b", "别的会", 1_750_000_000, None);
        fixture.history.reconcile(&fixture.storage).unwrap();

        // `%` 应当按字面匹配，而不是通配所有会议
        let meetings = fixture.history.list(Some("%")).unwrap();
        assert_eq!(meetings.len(), 1);
        assert_eq!(meetings[0].title, "百分之百");
    }

    #[test]
    fn get_returns_parsed_segments_and_plain_text() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n第一段\n\n**2 · 00:00:03.000 --> 00:00:04.000**\n第二段\n\n"));

        let detail = fixture.history.get(&directory).unwrap();
        assert_eq!(detail.title, "周会");
        assert_eq!(detail.segments.len(), 2);
        assert_eq!(detail.segments[1].text, "第二段");
        assert_eq!(detail.transcript_text, "第一段\n第二段");
        assert_eq!(detail.audio_file.as_deref(), Some("recording.wav"));
        assert!(!detail.has_summary);
    }

    #[test]
    fn rename_updates_both_the_manifest_and_the_index() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "旧标题", 1_760_000_000, None);
        fixture.history.reconcile(&fixture.storage).unwrap();

        fixture.history.rename(&directory, "  新标题  ").unwrap();

        assert_eq!(read_manifest(&directory).unwrap().unwrap().title, "新标题");
        assert_eq!(fixture.history.list(None).unwrap()[0].title, "新标题");
    }

    #[test]
    fn rename_rejects_a_blank_title() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "旧标题", 1_760_000_000, None);
        assert!(fixture.history.rename(&directory, "   ").is_err());
        assert_eq!(read_manifest(&directory).unwrap().unwrap().title, "旧标题");
    }

    #[test]
    fn remove_deletes_the_directory_and_the_row() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "要删的会议", 1_760_000_000, None);
        fixture.history.reconcile(&fixture.storage).unwrap();

        fixture.history.remove(&fixture.storage, &directory).unwrap();

        assert!(!directory.exists());
        assert!(fixture.history.list(None).unwrap().is_empty());
        let rows: i64 = fixture
            .history
            .conn
            .query_row("SELECT COUNT(*) FROM meetings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn remove_refuses_paths_outside_the_storage_root() {
        let fixture = Fixture::new();
        let outsider = fixture._tmp.path().join("别处的会议");
        std::fs::create_dir_all(&outsider).unwrap();

        let error = fixture.history.remove(&fixture.storage, &outsider).unwrap_err();
        assert!(error.to_string().contains("存储目录之外"));
        assert!(outsider.exists());
    }

    #[test]
    fn remove_refuses_the_storage_root_itself() {
        let fixture = Fixture::new();
        assert!(fixture.history.remove(&fixture.storage, &fixture.storage).is_err());
        assert!(fixture.storage.exists());
    }

    #[test]
    fn remove_refuses_a_nested_directory() {
        let fixture = Fixture::new();
        let nested = fixture.storage.join("外层").join("内层");
        std::fs::create_dir_all(&nested).unwrap();
        assert!(fixture.history.remove(&fixture.storage, &nested).is_err());
        assert!(nested.exists());
    }

    #[test]
    fn index_directory_picks_up_a_single_new_meeting() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "新会议", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n刚转写完\n\n"));

        fixture.history.index_directory(&directory).unwrap();

        let meetings = fixture.history.list(None).unwrap();
        assert_eq!(meetings.len(), 1);
        assert_eq!(meetings[0].excerpt, "刚转写完");
    }

    fn sample_transcript() -> asr::Transcript {
        let markdown = "**1 · 00:00:01.000 --> 00:00:02.000**\n第一段\n\n";
        asr::Transcript {
            text: "第一段".into(),
            markdown: markdown.into(),
            segments: asr::parse_markdown(markdown),
            duration_secs: Some(2.0),
        }
    }

    /// 一次「跑在 CPU 上、耗时 21.1 秒」的转写。
    fn sample_run() -> asr::RunInfo {
        asr::RunInfo {
            backend: asr::Backend::Cpu,
            device: None,
            secs: 21.1,
        }
    }

    #[test]
    fn persist_transcript_writes_the_markdown_and_bumps_the_manifest() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, None);
        let before = read_manifest(&directory).unwrap().unwrap();

        persist_transcript(&directory, &sample_transcript(), &sample_run()).unwrap();

        let written = std::fs::read_to_string(directory.join(TRANSCRIPT_FILE)).unwrap();
        assert!(written.contains("第一段"));
        let after = read_manifest(&directory).unwrap().unwrap();
        assert_ne!(after.updated_at, before.updated_at);
        // 清单里已经有采集侧给的时长时，不要被转写末段时间戳覆盖
        assert_eq!(after.duration_secs, 42.5);
        // 实际后端与耗时都要落到清单里，详情页才有的显示
        assert_eq!(after.transcribe_secs, Some(21.1));
        assert_eq!(after.asr_backend.as_deref(), Some("CPU"));
        assert_eq!(after.asr_device, None);
    }

    #[test]
    fn persist_transcript_fills_in_the_duration_when_it_is_still_unknown() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "导入的音频", 1_760_000_000, None);
        let mut manifest = read_manifest(&directory).unwrap().unwrap();
        manifest.duration_secs = 0.0;
        write_manifest(&directory, &manifest).unwrap();

        persist_transcript(&directory, &sample_transcript(), &sample_run()).unwrap();

        assert_eq!(read_manifest(&directory).unwrap().unwrap().duration_secs, 2.0);
    }

    #[test]
    fn list_distinguishes_recorded_meetings_from_imported_audio() {
        let fixture = Fixture::new();
        let recorded = fixture.meeting("a", "录的会", 1_760_000_000, None);
        let imported = fixture.meeting("b", "导入的音频", 1_750_000_000, None);
        fixture.mark_imported(&imported);
        fixture.history.reconcile(&fixture.storage).unwrap();

        let meetings = fixture.history.list(None).unwrap();
        let recorded_row = meetings.iter().find(|m| m.directory.ends_with("a")).unwrap();
        let imported_row = meetings.iter().find(|m| m.directory.ends_with("b")).unwrap();
        assert!(!recorded_row.imported);
        assert!(imported_row.imported);
        assert!(recorded.exists());
    }

    #[test]
    fn write_summary_marks_the_meeting_as_having_one() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n讨论\n\n"));
        fixture.history.reconcile(&fixture.storage).unwrap();
        assert!(!fixture.history.list(None).unwrap()[0].has_summary);

        // 故意带上首尾空白：模型经常这么回，落盘前必须抹掉，
        // 否则详情页 `<pre>` 里看起来就是「纪要没顶格」。
        write_summary(&directory, "\n\n## 会议结论\n无\n\n", Some(8.3)).unwrap();
        fixture.history.index_directory(&directory).unwrap();

        assert_eq!(
            std::fs::read_to_string(directory.join(SUMMARY_FILE)).unwrap(),
            "## 会议结论\n无"
        );
        assert!(fixture.history.list(None).unwrap()[0].has_summary);
        let detail = fixture.history.get(&directory).unwrap();
        assert_eq!(detail.summary_markdown, "## 会议结论\n无");
        assert_eq!(detail.summary_secs, Some(8.3));
        // 只写纪要时不该顺手把转写耗时清掉（两项是分开记的）
        assert_eq!(detail.transcribe_secs, None);
    }

    /// 重新生成纪要时，上一版必须原样留档，不能凭空消失。
    #[test]
    fn rewriting_a_summary_archives_the_previous_version() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, None);

        write_summary(&directory, "第一版
", Some(1.0)).unwrap();
        write_summary(&directory, "第二版
", Some(2.0)).unwrap();

        // 当前版本只有新内容
        assert_eq!(
            std::fs::read_to_string(directory.join(SUMMARY_FILE)).unwrap(),
            "第二版"
        );
        let versions = list_summary_versions(&directory).unwrap();
        assert_eq!(versions.len(), 1, "应该刚好归档一版");
        assert_eq!(versions[0].chars, 3);
        assert_eq!(
            read_summary_version(&directory, &versions[0].file).unwrap(),
            "第一版"
        );
        // 归档目录里的文件不能影响「当前纪要」的判定
        assert!(directory.join(SUMMARIES_DIR).is_dir());
    }

    /// 空文件不算版本；不存在的目录返回空列表而不是报错。
    #[test]
    fn listing_versions_skips_empty_files_and_missing_folder() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, None);

        assert!(list_summary_versions(&directory).unwrap().is_empty());

        let folder = directory.join(SUMMARIES_DIR);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("2026-10-22 10-31-05.md"), "   
").unwrap();

        assert!(list_summary_versions(&directory).unwrap().is_empty());
    }

    /// 版本按时间倒序，显示时间由文件名还原。
    #[test]
    fn versions_are_listed_newest_first_with_readable_time() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, None);
        let folder = directory.join(SUMMARIES_DIR);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("2026-10-21 09-00-00.md"), "旧").unwrap();
        std::fs::write(folder.join("2026-10-22 10-31-05.md"), "新").unwrap();
        std::fs::write(folder.join("2026-10-22 10-31-05-2.md"), "同秒第二份").unwrap();

        let versions = list_summary_versions(&directory).unwrap();
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[0].created_at, "2026-10-22 10:31:05");
        assert_eq!(versions[1].created_at, "2026-10-22 10:31:05");
        assert_eq!(versions[2].created_at, "2026-10-21 09:00:00");
        assert_eq!(versions[2].chars, 1);
    }

    /// 删除只动归档，不动当前纪要。
    #[test]
    fn deleting_a_version_leaves_the_current_summary_alone() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, None);
        write_summary(&directory, "第一版", None).unwrap();
        write_summary(&directory, "第二版", None).unwrap();
        let file = list_summary_versions(&directory).unwrap()[0].file.clone();

        delete_summary_version(&directory, &file).unwrap();

        assert!(list_summary_versions(&directory).unwrap().is_empty());
        assert_eq!(
            std::fs::read_to_string(directory.join(SUMMARY_FILE)).unwrap(),
            "第二版"
        );
    }

    /// 版本名来自前端，必须挡住路径穿越。
    #[test]
    fn version_names_cannot_escape_the_summaries_folder() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, None);

        for bad in ["../metadata.json", r"..\metadata.json", "summary.md", ""] {
            assert!(
                read_summary_version(&directory, bad).is_err(),
                "应该拒绝：{bad}"
            );
        }
    }

    /// 磁盘上已经存在的老纪要可能带开头空行，读出来也要抹掉。
    #[test]
    fn a_summary_file_with_leading_blank_lines_reads_back_trimmed() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n讨论\n\n"));
        std::fs::write(directory.join(SUMMARY_FILE), "\n\n## 会议结论\n无\n\n").unwrap();

        let detail = fixture.history.get(&directory).unwrap();
        assert_eq!(detail.summary_markdown, "## 会议结论\n无");
        assert!(detail.has_summary);
    }

    /// 空 `summary.md` 不算有纪要 —— 列表与详情必须同口径，
    /// 否则会亮出一个点进去什么都没有的「纪要」标签。
    #[test]
    fn an_empty_summary_file_does_not_count_as_a_summary() {
        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, Some("**1 · 00:00:01.000 --> 00:00:02.000**\n讨论\n\n"));
        std::fs::write(directory.join(SUMMARY_FILE), "   \n\n").unwrap();
        fixture.history.index_directory(&directory).unwrap();

        assert!(!fixture.history.list(None).unwrap()[0].has_summary);
        assert!(!fixture.history.get(&directory).unwrap().has_summary);
    }

    /// 「转写执行过但没人声」不能和「压根没转过」混为一谈 ——
    /// 以前两者都看正文是否为空，列表里一律显示「未转写」，
    /// 用户会以为转写根本没跑（其实跑了，只是这段录音没说话）。
    #[test]
    fn a_silent_recording_is_transcribed_but_has_no_transcript() {
        let fixture = Fixture::new();

        // 转写跑完了，但一个字都没识别出来
        let silent = fixture.meeting("silent", "静音会议", 1_760_000_100, Some(""));
        let mut manifest = read_manifest(&silent).unwrap().unwrap();
        manifest.transcribe_secs = Some(1.2);
        manifest.updated_at = timestamp_at(Local::now());
        write_manifest(&silent, &manifest).unwrap();

        // 压根没转过
        let untouched = fixture.meeting("untouched", "没转过", 1_760_000_000, None);

        fixture.history.index_directory(&silent).unwrap();
        fixture.history.index_directory(&untouched).unwrap();

        let rows = fixture.history.list(None).unwrap();
        let silent_row = rows.iter().find(|row| row.directory == key(&silent)).unwrap();
        let untouched_row = rows
            .iter()
            .find(|row| row.directory == key(&untouched))
            .unwrap();

        assert!(silent_row.transcribed, "跑完了就该算「转写已执行」");
        assert!(!silent_row.has_transcript, "没识别出文字，正文是空的");
        assert!(!untouched_row.transcribed, "没跑过就是没跑过");
        assert!(!untouched_row.has_transcript);

        // 详情页也要能区分，否则只能靠正文猜
        assert!(fixture.history.get(&silent).unwrap().transcribed);
        assert!(!fixture.history.get(&untouched).unwrap().transcribed);
    }

    /// 老版本清单里没有 `transcribe_secs`，那时转写过的会议会有正文却没耗时。
    /// 只要正文非空就仍算「执行过」，否则升级后老会议的「未转写」标签会集体冒出来。
    #[test]
    fn a_legacy_meeting_with_text_counts_as_transcribed() {
        let fixture = Fixture::new();
        let directory = fixture.meeting(
            "legacy",
            "老会议",
            1_760_000_000,
            Some("**1 · 00:00:01.000 --> 00:00:02.000**\n讨论\n\n"),
        );
        // 前提：这份清单确实没有耗时字段
        assert!(
            read_manifest(&directory)
                .unwrap()
                .unwrap()
                .transcribe_secs
                .is_none()
        );

        fixture.history.index_directory(&directory).unwrap();
        let row = &fixture.history.list(None).unwrap()[0];
        assert!(row.transcribed);
        assert!(row.has_transcript);
    }

    #[test]
    fn write_summary_keeps_the_transcription_stats_intact() {        let fixture = Fixture::new();
        let directory = fixture.meeting("a", "周会", 1_760_000_000, None);
        persist_transcript(&directory, &sample_transcript(), &sample_run()).unwrap();

        write_summary(&directory, "## 会议结论\n无\n", Some(8.3)).unwrap();

        let manifest = read_manifest(&directory).unwrap().unwrap();
        assert_eq!(manifest.transcribe_secs, Some(21.1));
        assert_eq!(manifest.asr_backend.as_deref(), Some("CPU"));
        assert_eq!(manifest.summary_secs, Some(8.3));
    }

    #[test]
    fn export_contains_metadata_summary_and_transcript() {
        let fixture = Fixture::new();
        let directory = fixture.meeting(
            "a",
            "季度复盘",
            1_760_000_000,
            Some("**1 · 00:00:01.000 --> 00:00:02.000**\n讨论了预算\n\n"),
        );
        fixture.mark_imported(&directory);
        write_summary(&directory, "## 会议结论\n预算通过\n", Some(8.3)).unwrap();
        let mut detail = fixture.history.get(&directory).unwrap();
        detail.duration_secs = 3725.0;
        detail.transcribe_secs = Some(21.1);
        // 引擎固定是 SenseVoice / CPU，导出件里不再写这一行 ——
        // 清单里的字段仍然保留，只是不给用户看了。
        detail.asr_backend = Some("Vulkan".into());
        detail.asr_device = Some("NVIDIA GeForce GTX 1060".into());

        let markdown = export_markdown(&detail);

        assert!(markdown.starts_with("# 季度复盘\n"));
        assert!(markdown.contains("- 时长：1:02:05\n"));
        assert!(markdown.contains("- 来源：导入的音频\n"));
        assert!(!markdown.contains("转写引擎"));
        assert!(markdown.contains("- 转写耗时：21.1 秒\n"));
        assert!(markdown.contains("- 纪要耗时：8.3 秒\n"));
        assert!(markdown.contains("## 会议纪要\n\n## 会议结论\n预算通过"));
        assert!(markdown.contains("## 转写全文"));
        // mac 风格：`[时:分:秒] 正文`；这一场没做说话人分离，所以没有「说话人 N」。
        assert!(markdown.contains("[00:00:01] 讨论了预算"));
    }

    #[test]
    fn export_omits_the_engine_lines_when_nothing_was_recorded() {
        let fixture = Fixture::new();
        let directory = fixture.meeting(
            "a",
            "周会",
            1_760_000_000,
            Some("**1 · 00:00:01.000 --> 00:00:02.000**\n排期\n\n"),
        );

        let markdown = export_markdown(&fixture.history.get(&directory).unwrap());

        assert!(!markdown.contains("转写引擎"));
        assert!(!markdown.contains("转写耗时"));
        assert!(!markdown.contains("纪要耗时"));
    }

    #[test]
    fn format_secs_reads_naturally_on_both_sides_of_a_minute() {
        assert_eq!(format_secs(21.14), "21.1 秒");
        assert_eq!(format_secs(0.0), "0.0 秒");
        assert_eq!(format_secs(65.0), "1 分 05 秒");
        assert_eq!(format_secs(-1.0), "0.0 秒");
    }

    #[test]
    fn export_omits_the_summary_section_when_there_is_none() {
        let fixture = Fixture::new();
        let directory = fixture.meeting(
            "a",
            "周会",
            1_760_000_000,
            Some("**1 · 00:00:01.000 --> 00:00:02.000**\n排期\n\n"),
        );

        let markdown = export_markdown(&fixture.history.get(&directory).unwrap());

        assert!(!markdown.contains("## 会议纪要"));
        assert!(markdown.contains("- 来源：本应用录制\n"));
        assert!(markdown.contains("## 转写全文"));
    }

    #[test]
    fn a_stale_index_is_rebuilt_when_the_schema_version_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("history.db");
        // 假装这是上一版写的库：结构对不上、user_version 也是旧的
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(LEGACY_V1_SCHEMA).unwrap();
        }

        let history = History::open(&db_path).unwrap();

        // 旧行被清掉，等着 reconcile 重新读回来
        let rows: i64 = history
            .conn
            .query_row("SELECT COUNT(*) FROM meetings", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        let version: i32 = history
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        // 光查行数不够 —— 老表只是缺列，DELETE 之后行数照样是 0，缺列却还在，
        // 用户那边就是这个表现（`no such column: imported`）。
        // 必须真的跑一遍列表查询（它 SELECT 了 `imported`）才算验证到。
        history
            .list(None)
            .expect("重建后的表必须带 imported 列，否则列表查询会报 no such column");
    }

    /// 用户实机上报的那个 bug：`no such column: imported`。
    ///
    /// 根因不是「版本号没变」，恰恰相反 —— 当时那个坏版本**已经把版本号写成 2 了**，
    /// 但用的是 `DELETE FROM`（只清行）而不是 `DROP TABLE`（改结构），
    /// 于是「版本号说是新结构、表其实还是旧的」这个自相矛盾的状态被固化下来。
    /// 光把 `DELETE` 改成 `DROP` 救不了这批库，必须再 +1 版本号才会重新触发重建。
    #[test]
    fn a_database_stamped_with_the_broken_v2_is_rebuilt_too() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("history.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(LEGACY_V1_SCHEMA).unwrap();
            // 坏版本留下的指纹：结构是 v1 的，版本号却已经是 2
            conn.pragma_update(None, "user_version", 2).unwrap();
        }

        let history = History::open(&db_path).unwrap();
        history
            .list(None)
            .expect("被写成 v2 的坏库也必须重建，否则用户永远卡在 no such column");
        let version: i32 = history
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }
}
