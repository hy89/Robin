//! 长任务（转写 / 纪要）的人为中断。
//!
//! 前端点「停止」→ `cancel_job` 命令 → 这里置位，并且**杀掉正在跑的 ASR 子进程**。
//!
//! 两条路径的取消方式不同，这是刻意的：
//!
//! - **ASR**：`Command::output()` 会一直等到子进程自己退出。把 async future 丢掉
//!   是停不掉一个正在推理的 exe 的，必须按 PID 杀进程。
//! - **纪要**：纯 async + HTTP。`tokio::select!` 把 future 丢掉即可，
//!   `reqwest` 的连接随之取消。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::Notify;

/// 统一的「已中断」文案。前端按它把任务判成「已中断」而不是「出错」。
pub const CANCELLED_MESSAGE: &str = "已中断";

static CANCELLED: AtomicBool = AtomicBool::new(false);
static NOTIFY: OnceLock<Arc<Notify>> = OnceLock::new();
/// 正在跑的 ASR 子进程 PID。
static CHILD_PID: Mutex<Option<u32>> = Mutex::new(None);

fn notify() -> &'static Arc<Notify> {
    NOTIFY.get_or_init(|| Arc::new(Notify::new()))
}

/// 开始一个新任务：清掉上一次的取消标记。
///
/// 每个长任务的入口都要调一次，否则上一次的「已取消」会立刻把新任务也打断。
pub fn begin() {
    CANCELLED.store(false, Ordering::SeqCst);
}

pub fn is_cancelled() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}

/// 请求中断。幂等，重复点「停止」没有副作用。
pub fn request() {
    CANCELLED.store(true, Ordering::SeqCst);
    // 用 `notify_one` 而不是 `notify_waiters`：前者在没有等待者时会**存下一个许可**，
    // 于是「置位」与「开始等待」之间的那个空隙不会把信号丢掉。
    notify().notify_one();
    kill_child();
}

/// 等一个「已被取消」的信号；已经取消过就立刻返回。
///
/// 与 `tokio::select!` 搭配使用：谁先完成听谁的。
pub async fn wait_cancelled() {
    loop {
        if is_cancelled() {
            return;
        }
        notify().notified().await;
        if is_cancelled() {
            return;
        }
    }
}

/// 登记正在跑的子进程，取消时按它杀。
pub fn register_child(pid: u32) {
    if let Ok(mut slot) = CHILD_PID.lock() {
        *slot = Some(pid);
    }
}

/// 子进程已经正常退出，注销登记 —— 免得之后点「停止」去杀一个复用了的 PID。
pub fn clear_child() {
    if let Ok(mut slot) = CHILD_PID.lock() {
        *slot = None;
    }
}

#[cfg(target_os = "windows")]
fn kill_child() {
    let pid = CHILD_PID.lock().ok().and_then(|mut slot| slot.take());
    let Some(pid) = pid else {
        return;
    };
    use std::os::windows::process::CommandExt;
    // 本程序是 GUI 子系统，直接起 taskkill 会闪一个黑框。
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

#[cfg(not(target_os = "windows"))]
fn kill_child() {
    // 其它平台暂不实现引擎进程中断 —— 本项目目前只验证了 Windows。
    // 置位仍然有效：下一次检查取消标记时就会提前退出。
    if let Ok(mut slot) = CHILD_PID.lock() {
        *slot = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 取消状态是**进程级全局**的，而 `cargo test` 默认并行跑多个测试 ——
    /// 不加锁的话，A 的 `begin()` 会把 B 刚 `request()` 的标记清掉，
    /// 表现就是「明明取消了却还在等」，非常难查。所以这几个测试串行执行。
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|error| error.into_inner())
    }

    #[test]
    fn begin_clears_a_previous_cancellation() {
        let _guard = serial();
        request();
        assert!(is_cancelled());
        begin();
        assert!(!is_cancelled());
    }

    #[test]
    fn request_is_idempotent() {
        let _guard = serial();
        begin();
        request();
        request();
        assert!(is_cancelled());
        begin();
    }

    #[test]
    fn registering_and_clearing_a_child_does_not_panic() {
        // 只验证登记/注销这条路径本身是安全的；真正杀进程的行为在 Windows 上
        // 由 `taskkill` 完成，不适合在单测里制造。
        let _guard = serial();
        register_child(u32::MAX);
        clear_child();
    }

    #[tokio::test]
    async fn waiting_returns_immediately_when_already_cancelled() {
        let _guard = serial();
        begin();
        request();
        // 已经置位时不该挂住
        tokio::time::timeout(std::time::Duration::from_secs(2), wait_cancelled())
            .await
            .expect("已取消时 wait_cancelled 应当立刻返回");
        begin();
    }

    #[tokio::test]
    async fn waiting_wakes_up_on_request() {
        let _guard = serial();
        begin();
        let task = tokio::spawn(async {
            wait_cancelled().await;
        });
        // 给等待方一个调度机会，再取消
        tokio::task::yield_now().await;
        request();
        tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .expect("取消后应当立刻醒来")
            .unwrap();
        begin();
    }
}
