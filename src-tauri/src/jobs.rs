//! 后台任务登记：同一时间只允许一个「重新转写 / 生成纪要」。
//!
//! 为什么需要它：
//!
//! - 详情页把任务状态放在组件里，切页就丢了。任务本身是后端在跑，前端需要
//!   一个**进程内**的权威记录，才能在切回来 / 窗口重载时把任务条恢复出来；
//! - `cancel.rs` 是全局单例（一个取消标记 + 一个子进程 PID）。两个任务并行会
//!   互相清标记、互相杀进程，所以必须在入口挡住第二个。
//!
//! `Guard` 用 `Drop` 清登记：任何提前 return、报错、甚至 panic 都不会留下
//! 「任务还在跑」的幽灵状态。

use std::sync::{Mutex, OnceLock};

use serde::Serialize;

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
    pub kind: Kind,
    /// 会议目录（绝对路径）。
    pub directory: String,
    /// 会议标题，读不到清单时退化成目录名。
    pub title: String,
    /// Unix 秒。前端用它算「已运行 N 秒」。
    pub started_at: i64,
}

/// `(自增 id, 任务快照, 是否由详情页手动发起)`。
///
/// 录音 / 导入流水线也会走这两个命令，但它们有自己的进度 UI（`session.phase`），
/// 不能同时再在侧栏冒出一条任务条 —— 所以只有 `manual = true` 才对外发事件、
/// 才会被 `current_manual()` 看到。占位与互斥对两种来源一视同仁。
type Slot = Option<(u64, Info, bool)>;

static ACTIVE: OnceLock<Mutex<Slot>> = OnceLock::new();

fn slot() -> &'static Mutex<Slot> {
    ACTIVE.get_or_init(|| Mutex::new(None))
}

fn next_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// 正在跑的任务；`None` 表示空闲。
pub fn current() -> Option<Info> {
    slot()
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|(_, info, _)| info.clone()))
}

/// 只关心「详情页手动发起」的任务 —— 侧栏任务条与 `job_state` 用它。
pub fn current_manual() -> Option<Info> {
    slot()
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .filter(|(_, _, manual)| *manual)
                .map(|(_, info, _)| info.clone())
        })
}

/// 登记一个新任务。已有任务在跑时返回一句可以直接给用户看的话。
pub fn begin(kind: Kind, dir: &std::path::Path, manual: bool) -> Result<Guard, String> {
    let mut guard = slot().lock().map_err(|_| "任务状态被占用，请重启应用".to_string())?;
    if let Some((_, running, _)) = guard.as_ref() {
        return Err(format!(
            "正在为「{}」{}，请等它结束再试",
            running.title,
            running.kind.action()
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
        kind,
        directory: dir.to_string_lossy().to_string(),
        title,
        started_at: chrono::Utc::now().timestamp(),
    };
    let id = next_id();
    *guard = Some((id, info, manual));
    Ok(Guard { id })
}

/// 任务结束（成功 / 失败 / 中断都算）时清登记。离开作用域自动执行。
#[derive(Debug)]
pub struct Guard {
    id: u64,
}

impl Guard {
    pub fn info(&self) -> Option<Info> {
        slot()
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .filter(|(id, _, _)| *id == self.id)
                    .map(|(_, info, _)| info.clone())
            })
    }

    /// 手动发起的任务才需要发事件、才该出现在侧栏。
    pub fn is_manual(&self) -> bool {
        slot()
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .filter(|(id, _, _)| *id == self.id)
                    .map(|(_, _, manual)| *manual)
            })
            .unwrap_or(false)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Ok(mut guard) = slot().lock() {
            // 只清自己那条：万一实现出错让两个 Guard 同时存在，不要互相误删。
            if guard.as_ref().is_some_and(|(id, _, _)| *id == self.id) {
                *guard = None;
            }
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
        assert!(current().is_none());
        let dir = PathBuf::from(r"C:\Meetings\2026-10-22 09-00");
        let job = begin(Kind::Transcribe, &dir, true).unwrap();
        let info = job.info().unwrap();
        assert_eq!(info.title, "2026-10-22 09-00");
        assert_eq!(info.kind, Kind::Transcribe);
        drop(job);
        assert!(current().is_none());
    }

    /// 第二个任务被挡住，且错误信息里带第一场的标题。
    #[test]
    fn a_second_job_is_rejected_until_the_first_finishes() {
        let _guard = serial();
        let dir = PathBuf::from(r"C:\Meetings\A");
        let first = begin(Kind::Summary, &dir, true).unwrap();
        let error = begin(Kind::Transcribe, &dir, true).unwrap_err();
        assert!(error.contains("生成纪要"), "实际：{error}");
        drop(first);
        // 第一场结束后可以开始新任务
        let second = begin(Kind::Transcribe, &dir, true).unwrap();
        drop(second);
        assert!(current().is_none());
    }
}
