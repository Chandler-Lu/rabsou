// SPDX-License-Identifier: AGPL-3.0-only
//! 只读打开规模测试库，测量含项目、目录、文件清单和引擎的桌面会话，不启动网页组件。
#[cfg(target_os = "macos")]
fn resident() -> std::io::Result<u64> {
    indexer::current_rss()
}

#[cfg(not(target_os = "macos"))]
fn resident() -> std::io::Result<u64> {
    Err(std::io::Error::other(
        "此探针需要 macOS，其他平台请使用命令行规模基准",
    ))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("需要合成资料库目录")?;
    let base = resident()?;
    let start = std::time::Instant::now();
    let session = rabsou::Session::open(std::path::Path::new(&path), 1, 0)?;
    let elapsed = start.elapsed();
    let rss = resident()?;
    let count = session.status.indexed;
    println!(
        "已索引={count} 会话打开毫秒={} 基础字节={base} 空闲字节={rss}",
        elapsed.as_millis()
    );
    std::hint::black_box(session);
    Ok(())
}
