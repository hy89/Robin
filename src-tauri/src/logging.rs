//! 运行日志：写到**安装目录下的 `logs/`**（和 `Meetings/` 并列，用户一眼能找到），
//! 文件名带日期（`robin-2026-10-17.log`），按天轮转、默认保留 7 天。
//!
//! 为什么要有它：打包后是 GUI 进程，**stderr 没人看得到**。纪要生成失败时界面上
//! 只有一句「纪要生成失败：…」，拿不到请求地址、HTTP 状态码、响应体，用户无从排查 ——
//! 已经真实踩过一次（`api_base_url` 被填成完整端点，代码又拼了一次 → 404，
//! 但报错完全看不出是地址重复）。
//!
//! ⚠️ **API Key 绝对不能进日志**，写之前一律过 [`redact`]。

use chrono::{Days, Local, NaiveDate};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
/// 串行化写入，避免多线程（录音上报线程 / tokio 任务）交错成半行。
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 单条日志里最多记多少字符的响应体，避免一整页 JSON 把日志冲垮。
const BODY_PREVIEW_CHARS: usize = 1500;

/// 日志文件名前缀，`prune` 靠它认自己的文件（不碰目录里别的东西）。
const FILE_PREFIX: &str = "robin-";
const FILE_SUFFIX: &str = ".log";

/// 初始化日志目录并清一次过期文件。重复调用只生效第一次。
pub fn init(dir: PathBuf, retention_days: u64) {
    if LOG_DIR.set(dir.clone()).is_err() {
        return;
    }
    if let Err(error) = fs::create_dir_all(&dir) {
        // 日志没起来不该拦住应用启动，退回 stderr 说一声就够。
        eprintln!("创建日志目录失败（{}）：{error}", dir.display());
        return;
    }
    prune(retention_days);
}

/// 当前日志目录；未初始化时为 `None`（单测、CLI 场景）。
pub fn log_dir() -> Option<PathBuf> {
    LOG_DIR.get().cloned()
}

pub fn info(message: impl AsRef<str>) {
    write("INFO", message.as_ref());
}

pub fn warn(message: impl AsRef<str>) {
    write("WARN", message.as_ref());
}

pub fn error(message: impl AsRef<str>) {
    write("ERROR", message.as_ref());
}

fn write(level: &str, message: &str) {
    let now = Local::now();
    let line = format!(
        "{} [{}] {}\n",
        now.format("%Y-%m-%d %H:%M:%S%.3f"),
        level,
        message
    );
    // 开发时（有终端）也顺手打一份，方便边改边看。
    eprint!("{line}");

    let Some(path) = file_path(now.date_naive()) else {
        return;
    };
    let _guard = WRITE_LOCK.lock();
    match OpenOptions::new().create(true).append(true).open(&path) {
        Ok(mut file) => {
            if let Err(error) = file.write_all(line.as_bytes()) {
                eprintln!("写入日志失败（{}）：{error}", path.display());
            }
        }
        Err(error) => eprintln!("打开日志文件失败（{}）：{error}", path.display()),
    }
}

fn file_path(date: NaiveDate) -> Option<PathBuf> {
    let dir = log_dir()?;
    Some(dir.join(format!(
        "{FILE_PREFIX}{}{FILE_SUFFIX}",
        date.format("%Y-%m-%d")
    )))
}

/// 当前该打开的那个日志文件。
///
/// 优先今天的；今天还没写过任何日志（比如刚过零点）就退回目录里**最新**的一个 ——
/// 用户点「打开日志文件」的时机往往正是「刚刚出错」，不该打开一个不存在的路径。
pub fn current_file() -> Option<PathBuf> {
    let today = file_path(Local::now().date_naive())?;
    if today.is_file() {
        return Some(today);
    }
    let dir = log_dir()?;
    let mut newest: Option<(NaiveDate, PathBuf)> = None;
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(date) = parse_log_date(&name) else {
            continue;
        };
        if newest.as_ref().map(|(latest, _)| date > *latest).unwrap_or(true) {
            newest = Some((date, entry.path()));
        }
    }
    newest.map(|(_, path)| path)
}

/// 删掉超过保留期的日志文件。只认自己写的 `robin-YYYY-MM-DD.log`。
pub fn prune(retention_days: u64) {
    let Some(dir) = log_dir() else {
        return;
    };
    let cutoff = Local::now().date_naive() - Days::new(retention_days.max(1));
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(date) = parse_log_date(&name) else {
            continue;
        };
        if date < cutoff {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// 从文件名里取日期；不是日志文件就返回 `None`。
fn parse_log_date(name: &str) -> Option<NaiveDate> {
    let stem = name.strip_prefix(FILE_PREFIX)?.strip_suffix(FILE_SUFFIX)?;
    NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()
}

/// 脱敏：只留头尾各 3 位，中间打码，并给出长度 —— 长度能帮用户确认「是不是少粘了一段」，
/// 又不足以还原出密钥。
pub fn redact(secret: &str) -> String {
    let secret = secret.trim();
    if secret.is_empty() {
        return "(未填写)".into();
    }
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 8 {
        return format!("{}（共 {} 位）", "*".repeat(chars.len()), chars.len());
    }
    let head: String = chars.iter().take(3).collect();
    let tail: String = chars.iter().skip(chars.len() - 3).collect();
    format!("{head}***{tail}（共 {} 位）", chars.len())
}

/// 响应体预览：压成一行并截断。日志要的是「服务端到底说了什么」，
/// 不是把整个 JSON 抄一遍。
pub fn preview(body: &str) -> String {
    snippet(body, BODY_PREVIEW_CHARS)
}

/// 取前 `chars` 个字符、压成一行。
///
/// 用于「看一眼模型到底回了什么」—— 模型偶尔会回一段莫名其妙的东西
/// （比如整篇纪要三个小节全是「无」），不记下来就永远查不出原因。
pub fn snippet(body: &str, chars: usize) -> String {
    let flattened = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let total = flattened.chars().count();
    if total <= chars {
        return flattened;
    }
    let head: String = flattened.chars().take(chars).collect();
    format!("{head}…（共 {total} 字符）")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_never_leaks_the_middle_of_a_key() {
        let key = "sk-abcdefghijklmnop";
        let masked = redact(key);
        assert!(masked.starts_with("sk-"));
        assert!(masked.contains("***"));
        // 中段一个字符都不能露
        assert!(!masked.contains("defghijklmn"));
        // 长度信息保留，方便确认密钥有没有粘漏
        assert!(masked.contains(&key.chars().count().to_string()));
    }

    #[test]
    fn redact_handles_short_and_empty_keys() {
        assert_eq!(redact(""), "(未填写)");
        assert_eq!(redact("   "), "(未填写)");
        // 短密钥整串打码，不留可辨认的头尾
        let masked = redact("abc123");
        assert_eq!(masked, "******（共 6 位）");
    }

    #[test]
    fn preview_flattens_and_truncates() {
        assert_eq!(preview("{\n  \"a\": 1\n}"), "{ \"a\": 1 }");
        let long = "字".repeat(BODY_PREVIEW_CHARS + 10);
        let short = preview(&long);
        assert!(short.ends_with("…（共 1510 字符）"));
    }

    #[test]
    fn snippet_keeps_only_the_head_and_says_how_long_it_was() {
        assert_eq!(snippet("很短的正文", 200), "很短的正文");
        let long = "字".repeat(500);
        let out = snippet(&long, 200);
        assert!(out.starts_with(&"字".repeat(200)));
        assert!(out.ends_with("…（共 500 字符）"));
        // 换行要压平，否则一条日志会被拆成好几行
        assert_eq!(snippet("第一行\n第二行", 200), "第一行 第二行");
    }

    #[test]
    fn parse_log_date_only_accepts_our_own_files() {
        assert_eq!(
            parse_log_date("robin-2026-10-17.log"),
            NaiveDate::from_ymd_opt(2026, 10, 17)
        );
        assert_eq!(parse_log_date("robin-不是日期.log"), None);
        assert_eq!(parse_log_date("别的文件.log"), None);
        assert_eq!(parse_log_date("robin-2026-10-17.txt"), None);
    }

    #[test]
    fn writing_without_init_is_a_no_op() {
        // 未初始化（单测 / CLI）时不该 panic，只是不落盘。
        info("这条只会打到 stderr");
        assert!(log_dir().is_none());
    }
}
