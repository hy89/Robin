//! 长任务（转写 / 纪要）的人为中断。
//!
//! 每个任务（由 `jobs::begin` 登记）持有自己的 `Token`：多个任务可以并行跑，
//! 点「停止」只作用在对应的那一个，不会把别的任务一起打断。
//!
//! - **ASR**：VAD 是外部 exe。取消时按 PID 杀掉属于这个 token 的子进程；
//!   进程内的 SenseVoice 解码在每段之间检查 `is_cancelled`。
//! - **纪要**：纯 async + HTTP。`tokio::select!` 把 future 丢掉即可。
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

/// 统一的「已中断」文案。前端按它把任务判成「已中断」而不是「出错」。
pub const CANCELLED_MESSAGE: &str = "已中断";

struct Inner {
    cancelled: AtomicBool,
    notify: Notify,
    /// 这个任务正在跑的 ASR 子进程 PID。
    child_pid: Mutex<Option<u32>>,
}

/// 一个任务的取消令牌。克隆出来的是同一个令牌。
#[derive(Clone)]
pub struct Token {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Token")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl Token {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                cancelled: AtomicBool::new(false),
                notify: Notify::new(),
                child_pid: Mutex::new(None),
            }),
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// 请求中断。幂等，重复点「停止」没有副作用。
    pub fn request(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        // 用 `notify_one` 而不是 `notify_waiters`：前者在没有等待者时会**存下一个许可**，
        // 于是「置位」与「开始等待」之间的那个空隙不会把信号丢掉。
        self.inner.notify.notify_one();
        self.kill_child();
    }

    /// 等一个「已被取消」的信号；已经取消过就立刻返回。
    /// 与 `tokio::select!` 搭配使用：谁先完成听谁的。
    pub async fn wait_cancelled(&self) {
        loop {
            if self.is_cancelled() {
                return;
            }
            self.inner.notify.notified().await;
            if self.is_cancelled() {
                return;
            }
        }
    }

    /// 登记正在跑的子进程，取消时按它杀。
    pub fn register_child(&self, pid: u32) {
        if let Ok(mut slot) = self.inner.child_pid.lock() {
            *slot = Some(pid);
        }
    }

    /// 子进程已经正常退出，注销登记 —— 免得之后点「停止」去杀一个复用了的 PID。
    pub fn clear_child(&self) {
        if let Ok(mut slot) = self.inner.child_pid.lock() {
            *slot = None;
        }
    }

    #[cfg(target_os = "windows")]
    fn kill_child(&self) {
        let pid = self.inner.child_pid.lock().ok().and_then(|mut slot| slot.take());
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
    fn kill_child(&self) {
        // 其它平台暂不实现引擎进程中断 —— 本项目目前只验证了 Windows。
        // 置位仍然有效：下一次检查取消标记时就会提前退出。
        if let Ok(mut slot) = self.inner.child_pid.lock() {
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_token_is_not_cancelled() {
        assert!(!Token::new().is_cancelled());
    }

    #[test]
    fn request_is_idempotent() {
        let token = Token::new();
        token.request();
        token.request();
        assert!(token.is_cancelled());
    }

    #[test]
    fn registering_and_clearing_a_child_does_not_panic() {
        // 只验证登记/注销这条路径本身是安全的；真正杀进程的行为在 Windows 上
        // 由 `taskkill` 完成，不适合在单测里制造。
        let token = Token::new();
        token.register_child(u32::MAX);
        token.clear_child();
    }

    #[tokio::test]
    async fn waiting_returns_immediately_when_already_cancelled() {
        let token = Token::new();
        token.request();
        tokio::time::timeout(std::time::Duration::from_secs(2), token.wait_cancelled())
            .await
            .expect("已取消时 wait_cancelled 应当立刻返回");
    }

    #[tokio::test]
    async fn waiting_wakes_up_on_request() {
        let token = Token::new();
        let waiter = token.clone();
        let task = tokio::spawn(async move {
            waiter.wait_cancelled().await;
        });
        tokio::task::yield_now().await;
        token.request();
        tokio::time::timeout(std::time::Duration::from_secs(2), task)
            .await
            .expect("取消后应当立刻醒来")
            .unwrap();
    }

    #[test]
    fn one_token_does_not_cancel_another() {
        let a = Token::new();
        let b = Token::new();
        a.request();
        assert!(a.is_cancelled());
        assert!(!b.is_cancelled());
    }
}
