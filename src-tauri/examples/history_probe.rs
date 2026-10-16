//! 会议历史自检：对指定目录跑一遍扫描 + 建索引，打印结果。
//!
//! 默认用**临时数据库**，不碰应用真正的 `history.db`，所以可以放心对着真实会议目录跑。
//! 注意它会像应用启动时那样给「有 recording.wav 但没有清单」的老目录补写
//! `metadata.json`（这就是 M2 → M3 的迁移）。
//!
//! 用法：
//! ```bash
//! cargo run --example history_probe -- "%APPDATA%\com.robin.desktop\Meetings"
//! cargo run --example history_probe -- "<存储目录>" "<db 路径>" "<搜索词>"
//! ```

use robin_lib::history::History;
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(storage_arg) = args.first() else {
        eprintln!("用法：cargo run --example history_probe -- <存储目录> [db 路径] [搜索词]");
        std::process::exit(2);
    };

    let storage = PathBuf::from(storage_arg);
    if !storage.is_dir() {
        eprintln!("存储目录不存在：{}", storage.display());
        std::process::exit(1);
    }

    // 临时目录要活到 main 结束，否则数据库文件会被提前删掉。
    let _temp;
    let db_path = match args.get(1).filter(|path| !path.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => {
            _temp = tempfile::tempdir().expect("创建临时目录失败");
            _temp.path().join("history.db")
        }
    };

    println!("存储目录：{}", storage.display());
    println!("数据库  ：{}", db_path.display());

    let history = History::open(&db_path).expect("打开数据库失败");
    history.reconcile(&storage).expect("扫描存储目录失败");

    let query = args.get(2).map(String::as_str);
    let meetings = history.list(query).expect("读取会议列表失败");

    match query {
        Some(query) => println!("\n搜索「{query}」命中 {} 场：", meetings.len()),
        None => println!("\n共 {} 场会议：", meetings.len()),
    }
    for (index, meeting) in meetings.iter().enumerate() {
        println!(
            "{:>3}. {:<26} 时长 {:>8.1}s  转写 {}  纪要 {}",
            index + 1,
            meeting.title,
            meeting.duration_secs,
            if meeting.has_transcript { "有" } else { "无" },
            if meeting.has_summary { "有" } else { "无" },
        );
        println!("     {}", meeting.directory);
        if !meeting.excerpt.is_empty() {
            println!("     摘要：{}", meeting.excerpt);
        }
    }
}
