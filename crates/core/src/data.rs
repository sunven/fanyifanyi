use serde::Serialize;
use std::{
    fs,
    io::Write,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

mod config;
mod history;
pub use config::*;
pub use history::*;

fn write_json(path: &Path, data: &impl Serialize) -> Result<(), String> {
    static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .ok_or_else(|| "本地数据存储路径无效".to_string())?;
    fs::create_dir_all(parent).map_err(|error| format!("创建本地数据目录失败: {error}"))?;
    let contents =
        serde_json::to_vec(data).map_err(|error| format!("序列化本地数据失败: {error}"))?;
    let name = path
        .file_name()
        .ok_or_else(|| "本地数据存储路径无效".to_string())?;
    let temporary = parent.join(format!(
        ".{}.{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|error| format!("创建本地数据临时文件失败: {error}"))?;
    let result = file.write_all(&contents).and_then(|_| file.sync_all());
    drop(file);
    let result = result.and_then(|_| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| format!("保存本地数据失败: {error}"))
}

#[cfg(test)]
mod tests;
