//! 会议目录：每场会议一个文件夹，文件夹本身就是这场会议的「真相」。
//!
//! 录音用时间戳命名，导入外部音频用文件名命名；
//! 清单（`metadata.json`）与转写（`transcript.md`）都落在同一个目录里，
//! 所以用户直接在资源管理器里搬动/删除目录，应用也能正确反映（见 `history.rs`）。

use anyhow::Result;
use chrono::{DateTime, Local};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct SessionPaths {
    pub directory: PathBuf,
    /// 最终录音（混音后）。
    pub recording: PathBuf,
    /// 仅麦克风的中间录音；只在同时采集系统声音时产生，混音后删除。
    pub microphone: PathBuf,
    /// 仅系统声音的中间录音；混音后删除。
    pub system: PathBuf,
}

impl SessionPaths {
    /// 录音：以时间戳命名。
    pub fn create(storage_root: &Path, now: DateTime<Local>) -> Result<Self> {
        Self::create_named(storage_root, &now.format("%Y-%m-%d %H-%M").to_string())
    }

    /// 用指定名字建会议目录；重名时依次追加 `-2` / `-3`。
    ///
    /// 导入外部音频时用原文件名，录音时用时间戳。
    pub fn create_named(storage_root: &Path, base_name: &str) -> Result<Self> {
        let base_name = base_name.trim();
        let base_name = if base_name.is_empty() {
            "会议"
        } else {
            base_name
        };
        let mut directory = storage_root.join(base_name);
        let mut suffix = 2;
        while directory.exists() {
            directory = storage_root.join(format!("{base_name}-{suffix}"));
            suffix += 1;
        }
        std::fs::create_dir_all(&directory)?;
        Ok(Self::from_directory(directory))
    }

    /// 已知目录时算出录音相关路径（不建目录、不校验存在性）。
    ///
    /// 只覆盖录音链路会直接读写的文件；清单 / 转写 / 纪要的路径由 `history.rs`
    /// 用它自己的文件名常量拼，不从这里取。
    pub fn from_directory(directory: PathBuf) -> Self {
        Self {
            recording: directory.join("recording.wav"),
            microphone: directory.join("microphone.wav"),
            system: directory.join("system.wav"),
            directory,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn creates_timestamped_session_paths() {
        let root = tempfile::tempdir().unwrap();
        let now = Local.with_ymd_and_hms(2026, 10, 10, 14, 30, 0).unwrap();
        let paths = SessionPaths::create(root.path(), now).unwrap();

        assert!(paths.directory.is_dir());
        assert_eq!(paths.directory.file_name().unwrap(), "2026-10-10 14-30");
        assert_eq!(paths.recording.file_name().unwrap(), "recording.wav");
        assert_eq!(paths.microphone.file_name().unwrap(), "microphone.wav");
        assert_eq!(paths.system.file_name().unwrap(), "system.wav");
    }

    #[test]
    fn creates_a_unique_directory_for_same_minute_recordings() {
        let root = tempfile::tempdir().unwrap();
        let now = Local.with_ymd_and_hms(2026, 10, 10, 14, 30, 0).unwrap();
        let first = SessionPaths::create(root.path(), now).unwrap();
        let second = SessionPaths::create(root.path(), now).unwrap();

        assert_ne!(first.directory, second.directory);
        assert!(second.directory.is_dir());
    }

    #[test]
    fn create_named_uses_the_given_name_and_dedupes() {
        let root = tempfile::tempdir().unwrap();
        let first = SessionPaths::create_named(root.path(), "周会录音").unwrap();
        let second = SessionPaths::create_named(root.path(), "周会录音").unwrap();

        assert_eq!(first.directory.file_name().unwrap(), "周会录音");
        assert_eq!(second.directory.file_name().unwrap(), "周会录音-2");
        assert!(first.directory.is_dir() && second.directory.is_dir());
    }

    #[test]
    fn create_named_falls_back_to_a_placeholder_for_blank_names() {
        let root = tempfile::tempdir().unwrap();
        let paths = SessionPaths::create_named(root.path(), "   ").unwrap();
        assert_eq!(paths.directory.file_name().unwrap(), "会议");
    }

    #[test]
    fn from_directory_derives_all_paths_without_touching_disk() {
        let paths = SessionPaths::from_directory(std::path::PathBuf::from("/tmp/某场会议"));
        assert!(!paths.directory.exists());
        assert_eq!(paths.recording.file_name().unwrap(), "recording.wav");
    }
}
