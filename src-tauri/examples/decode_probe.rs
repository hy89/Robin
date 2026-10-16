//! 音频解码探针：验证 symphonia 能否解开某个容器，以及解出来的采样规格。
//!
//! 用法：`cargo run --example decode_probe -- <音频文件> [输出 wav]`

use robin_lib::audio;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(input) = args.next() else {
        eprintln!("用法：cargo run --example decode_probe -- <音频文件> [输出 wav]");
        std::process::exit(2);
    };
    let input = PathBuf::from(input);
    let container = audio::sniff(&input);
    println!("容器：{}（原生支持：{}）", container.label(), container.is_native());

    let output = args.next().map(PathBuf::from);
    match audio::decode_to_wav(&input, output.as_deref()) {
        Ok(info) => {
            println!(
                "解码成功：{} Hz / {} 声道 / {:.2} 秒 / {} 帧 → {}",
                info.sample_rate,
                info.channels,
                info.duration_secs,
                info.frames,
                info.path.display()
            );
        }
        Err(error) => {
            println!("解码失败：{error:#}");
            std::process::exit(1);
        }
    }
}
