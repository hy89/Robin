//! 后台任务登记：转写 / 纪要可以并行跑，各自有独立的取消令牌。
//!
//! 最早这里同一时间只允许一个任务，因为 `cancel.rs` 是全局单例。现在录音处理
//! 放到了后台：上一场还在转写 / 生成纪要时，用户可以接着录下一场，所以改成
//! 多任务表：每个任务一条记录 + 自己的 `cancel::Token`，`cancel_job(id)` 只取消
//! 指定的那一条。
//!
//! 仍然挡同一会议目录上的第二个任务（同一份 transcript / summary 不能两边写）。
//!
//! `Guard` 用 `Drop` 清登记：任何提前 return、报错、甚至 panic 都不会留下
//! 「任务还在跑」的幽灵状态。

use std::sync::{Mutex, OnceLock};

use serde::Serialize;

use crate::cancel::Token;
use crate::history;

/// 任务种类。序列化成 `"transcribe"` / `"summary"`，前端按它决定文案。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Transcribe,
    Summary,
}

impl Kind {
    /// 侧栏任务条用的动词。
    pub fn action(&self) -> &'static str {
        match self {
            Kind::Transcribe => "转写",
            Kind::Summary => "生成纪要",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Kind::Transcribe => "转写",
            Kind::Summary => "生成纪要",
        }
    }
}

/// 前端需要的任务快照。`job_state` 命令直接返回它。
#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub id: u64,
    pub kind: Kind,
    /// 会议目录（绝对路径）。
    pub directory: String,
    /// 会议标题，读不到清单时退化成目录名。
    pub title: String,
    /// Unix 秒。前端用它算「已运行 N 秒」。
    pub started_at: i64,
    /// 是否由详情页手动发起（流水线是 false）。
    pub manual: bool,
}

struct Entry {
    info: Info,
    cancel: Token,
}

static ACTIVE: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();

fn registry() -> &'static Mutex<Vec<Entry>> {
    ACTIVE.get_or_init(|| Mutex::new(Vec::new()))
}

fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// 当前所有在跑的任务；空表示空闲。
pub fn current_all() -> Vec<Info> {
    registry()
        .lock()
        .map(|guard| guard.iter().map(|entry| entry.info.clone()).collect())
        .unwrap_or_default()
}

/// 登记一个新任务。同一会议目录已有任务在跑时返回一句可以直接给用户看的话。
pub fn begin(kind: Kind, dir: &std::path::Path, manual: bool) -> Result<Guard, String> {
    let mut guard = registry()
        .lock()
        .map_err(|_| "任务状态被占用，请重启应用".to_string())?;

    let directory = dir.to_string_lossy().to_string();
    if let Some(running) = guard.iter().find(|entry| entry.info.directory == directory) {
        return Err(format!(
            "正在为「{}」{}，请等它结束再试",
            running.info.title,
            running.info.kind.action()
        ));
    }

    let title = history::read_manifest(dir)
        .ok()
        .flatten()
        .map(|manifest| manifest.title)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| {
            dir.file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| dir.display().to_string())
        });

    let info = Info {
        id: next_id(),
        kind,
        directory,
        title,
        started_at: chrono::Utc::now().timestamp(),
        manual,
    };
    let cancel = Token::new();
    guard.push(Entry {
        info: info.clone(),
        cancel: cancel.clone(),
    });
    Ok(Guard { id: info.id, cancel })
}

/// 取消指定任务；返回是否找到该任务。
pub fn cancel(id: u64) -> bool {
    let token = registry()
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .iter()
                .find(|entry| entry.info.id == id)
                .map(|entry| entry.cancel.clone())
        });
    if let Some(token) = token {
        token.request();
        true
    } else {
        false
    }
}

/// 取消所有正在跑的任务（兼容旧的无参数调用）。
pub fn cancel_all() {
    let tokens: Vec<Token> = registry()
        .lock()
        .map(|guard| guard.iter().map(|entry| entry.cancel.clone()).collect())
        .unwrap_or_default();
    for token in tokens {
        token.request();
    }
}

/// 任务结束（成功 / 失败 / 中断都算）时清登记。离开作用域自动执行。
#[derive(Debug)]
pub struct Guard {
    id: u64,
    cancel: Token,
}

impl Guard {
    pub fn info(&self) -> Option<Info> {
        registry()
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .iter()
                    .find(|entry| entry.info.id == self.id)
                    .map(|entry| entry.info.clone())
            })
    }

    pub fn cancel_token(&self) -> Token {
        self.cancel.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// 手动发起的任务才在结束时弹「处理完成」提示（流水线由前端在整条跑完后弹）。
    pub fn is_manual(&self) -> bool {
        registry()
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .iter()
                    .find(|entry| entry.info.id == self.id)
                    .map(|entry| entry.info.manual)
            })
            .unwrap_or(false)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut guard) = registry().lock() {
            guard.retain(|entry| entry.info.id != self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 登记表是进程级全局的，测试默认并行跑 —— 串行化，否则互相抢位。
    static SERIAL: Mutex<()> = Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// 目录不存在时标题退化成目录名，任务仍然能开始。
    #[test]
    fn begin_falls_back_to_directory_name() {
        let _guard = serial();
        assert!(current_all().is_empty());
        let dir = PathBuf::from(r"C:\Meetings\2026-10-22 09-00");
        let job = begin(Kind::Transcribe, &dir, true).unwrap();
        let info = job.info().unwrap();
        assert_eq!(info.title, "2026-10-22 09-00");
        assert_eq!(info.kind, Kind::Transcribe);
        assert!(info.manual);
        drop(job);
        assert!(current_all().is_empty());
    }

    /// 同一个会议目录上的第二个任务被挡住，且错误信息里带第一场的标题。
    #[test]
    fn a_second_job_on_the_same_directory_is_rejected() {
        let _guard = serial();
        let dir = PathBuf::from(r"C:\Meetings\A");
        let first = begin(Kind::Summary, &dir, true).unwrap();
        let error = begin(Kind::Transcribe, &dir, true).unwrap_err();
        assert!(error.contains("生成纪要"), "实际：{error}");
        drop(first);
        let second = begin(Kind::Transcribe, &dir, true).unwrap();
        drop(second);
        assert!(current_all().is_empty());
    }

    /// 不同会议目录可以并行跑：上一场还在处理时能录下一场。
    #[test]
    fn jobs_on_different_directories_run_in_parallel() {
        let _guard = serial();
        let a = PathBuf::from(r"C:\Meetings\A");
        let b = PathBuf::from(r"C:\Meetings\B");
        let first = begin(Kind::Transcribe, &a, true).unwrap();
        let second = begin(Kind::Transcribe, &b, false).unwrap();
        assert_ne!(first.info().unwrap().id, second.info().unwrap().id);
        assert_eq!(current_all().len(), 2);
        drop(first);
        assert_eq!(current_all().len(), 1);
        drop(second);
        assert!(current_all().is_empty());
    }

    /// 取消指定任务只影响它自己。
    #[test]
    fn cancelling_one_job_leaves_the_other_alone() {
        let _guard = serial();
        let a = PathBuf::from(r"C:\Meetings\A");
        let b = PathBuf::from(r"C:\Meetings\B");
        let first = begin(Kind::Summary, &a, true).unwrap();
        let second = begin(Kind::Transcribe, &b, true).unwrap();
        assert!(cancel(first.info().unwrap().id));
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
        assert!(!cancel(u64::MAX));
        drop(first);
        drop(second);
    }
}
