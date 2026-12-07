use crate::{actions::command, store::Settings};
use std::{fs, io, path::Path, process::Stdio};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

/// 更新本地或 NAS 数据库，并转发子进程的标准输出和错误输出。
pub async fn update(
    settings: &Settings,
    target: &str,
    on_output: impl Fn(String),
) -> Result<(), String> {
    let mut fs = command(&settings.fs_binary);
    match target {
        "local" => run(fs.args(["updatedb", "update"]), &on_output).await,
        "nas" => {
            settings.validate_nas()?;
            let destination = dirs::home_dir().ok_or("无法定位主目录")?.join(".config/fs");
            let mut ssh = command("ssh");
            ssh.args([
                "-o",
                "BatchMode=yes",
                &settings.nas_host,
                "PATH=\"$HOME/.cargo/bin:$HOME/.local/bin:$PATH\" fs updatedb update",
            ]);
            run(&mut ssh, &on_output).await?;
            let source = settings.nas_database_dir.clone();
            tokio::task::spawn_blocking(move || {
                copy_fs_databases(Path::new(&source), &destination)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("同步 NAS 数据库失败：{e}"))?;
            run(fs.args(["config", "set", "locate", &settings.fs_search_config]), &on_output).await
        }
        _ => Err(format!("无效的更新目标：{target}")),
    }
}

#[cfg(target_os = "macos")]
pub async fn update_moved(settings: &Settings, source: &Path, target: Option<&Path>) -> Result<(), String> {
    let output = command(&settings.fs_binary)
        .args(["updatedb", "moved", "--"])
        .args(std::iter::once(source).chain(target))
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|error| format!("无法启动 fs：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("unknown index name: moved") || stderr.contains("unrecognized subcommand 'moved'") {
        return Err("请升级 fs 至支持 updatedb moved 的版本".into());
    }
    let detail = if stderr.trim().is_empty() { output.status.to_string() } else { stderr.trim().to_owned() };
    Err(format!("未能完整更新本地 fs 索引：{detail}"))
}

async fn run(command: &mut Command, on_output: &impl Fn(String)) -> Result<(), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("无法启动数据库更新：{e}"))?;
    let stdout = child.stdout.take().ok_or("无法读取标准输出")?;
    let stderr = child.stderr.take().ok_or("无法读取标准错误")?;
    let (status, (), ()) = tokio::try_join!(
        async { child.wait().await.map_err(|e| e.to_string()) },
        stream_output(stdout, on_output),
        stream_output(stderr, on_output),
    )?;
    if !status.success() {
        return Err(format!("数据库更新失败：{status}"));
    }
    Ok(())
}

async fn stream_output(
    mut stream: impl AsyncRead + Unpin,
    on_output: &impl Fn(String),
) -> Result<(), String> {
    let mut buffer = [0u8; 4096];
    let mut pending = Vec::new();
    loop {
        let n = stream.read(&mut buffer).await.map_err(|e| e.to_string())?;
        pending.extend_from_slice(&buffer[..n]);
        let end = match std::str::from_utf8(&pending) {
            Err(e) if e.error_len().is_none() && n != 0 => e.valid_up_to(),
            _ => pending.len(),
        };
        if end > 0 {
            on_output(String::from_utf8_lossy(&pending[..end]).into_owned());
            pending.drain(..end);
        }
        if n == 0 {
            return Ok(());
        }
    }
}

fn copy_fs_databases(source: &Path, destination: &Path) -> io::Result<()> {
    fs::create_dir_all(destination)?;
    let mut staged = Vec::new();
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("db") {
            continue;
        }
        if !path.is_file() {
            return Err(io::Error::other(format!("不是数据库文件：{}", path.display())));
        }
        let mut file = tempfile::NamedTempFile::new_in(destination)?;
        io::copy(&mut fs::File::open(&path)?, file.as_file_mut())?;
        file.as_file().sync_all()?;
        staged.push((file, destination.join(entry.file_name())));
    }
    if staged.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "未找到 .db 文件"));
    }
    // 同目录替换，避免搜索进程读到只复制了一半的数据库。
    for (file, target) in staged {
        file.persist(target).map_err(|error| error.error)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/fs_update.rs"]
mod tests;
