//! 会议纪要「对话调整」记录：持久化在会议目录的 `adjustments.json`。
//!
//! 每次调整记录「用户的修改要求 + 助手返回的修订版纪要」，既用于界面上的对话记录，
//! 也作为下一次调整的上下文（让模型知道之前聊过什么），重启应用后仍然保留。

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "adjustments.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    /// 用户提出的调整要求。
    pub instruction: String,
    /// 这一轮调整后生成的纪要正文。
    pub summary: String,
    /// 调整时间（可读时间戳）。
    pub created_at: String,
}

/// 读取某场会议的调整对话记录；文件不存在或损坏时返回空列表。
pub fn read(dir: &Path) -> Vec<Turn> {
    let path = dir.join(FILE);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<Turn>>(&raw) {
        Ok(turns) => turns,
        Err(error) => {
            crate::logging::warn(format!(
                "解析调整对话记录失败（{}）：{error}",
                path.display()
            ));
            Vec::new()
        }
    }
}

/// 追加一轮调整记录。
pub fn append(dir: &Path, instruction: &str, summary: &str) -> Result<()> {
    let mut turns = read(dir);
    turns.push(Turn {
        instruction: instruction.to_string(),
        summary: summary.to_string(),
        created_at: crate::history::timestamp_at(chrono::Local::now()),
    });
    let path = dir.join(FILE);
    let body = serde_json::to_string_pretty(&turns)?;
    std::fs::write(&path, body)
        .with_context(|| format!("写入调整对话记录失败：{}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_and_reads_turns_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(read(tmp.path()).is_empty());
        append(tmp.path(), "内容太多了，再总结一下", "## 精简版").unwrap();
        append(tmp.path(), "把待办部分保留", "## 最终版").unwrap();
        let turns = read(tmp.path());
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].instruction, "内容太多了，再总结一下");
        assert_eq!(turns[1].summary, "## 最终版");
    }

    #[test]
    fn broken_file_degrades_to_empty_history() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(FILE), "{ not json").unwrap();
        assert!(read(tmp.path()).is_empty());
    }
}
