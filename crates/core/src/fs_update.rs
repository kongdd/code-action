use crate::{actions::command, store::Settings};
#[cfg(target_os = "macos")]
use std::path::Path;
use std::process::Stdio;
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

/// 更新或同步 fs 索引，并转发子进程的标准输出和错误输出。
pub async fn update(
    settings: &Settings,
    target: &str,
    on_output: impl Fn(String),
) -> Result<(), String> {
    let mut fs = command(&settings.fs_binary);
    let cmd = match target {
        "local" => fs.arg("updatedb"),
        "nas" | "sync" => {
            settings.validate_nas()?;
            let action = if target == "nas" {
                // 主机未登记时，fs updatedb HOST 可能误更新本地同名索引。
                check_machine(settings).await?;
                "updatedb"
            } else {
                "sync"
            };
            // 本机配置会禁用远端分派；主机名也可能与子命令重名。
            fs.env_remove("FS_CONFIG")
                .env_remove("NASFIND_CONFIG")
                .args([action, "--", &settings.nas_host])
        }
        _ => return Err(format!("无效的更新目标：{target}")),
    };
    run(cmd, &on_output).await
}

async fn check_machine(settings: &Settings) -> Result<(), String> {
    #[derive(serde::Deserialize)]
    struct Machine {
        host: String,
    }

    let output = command(&settings.fs_binary)
        .args(["machine", "list", "--json"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("无法启动 fs machine list：{e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr.trim().is_empty() { output.status.to_string() } else { stderr.trim().to_owned() };
        return Err(format!("fs machine list 失败：{detail}"));
    }
    let machines: Vec<Machine> = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("无法解析 fs 主机列表：{e}"))?;
    let host = settings.nas_host.as_str();
    if !machines.iter().any(|machine| machine.host == host) {
        return Err(format!("未登记 NAS 主机 {host}，请先运行 fs machine add {host}"));
    }
    Ok(())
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
        .map_err(|e| format!("无法启动 fs 命令：{e}"))?;
    let stdout = child.stdout.take().ok_or("无法读取标准输出")?;
    let stderr = child.stderr.take().ok_or("无法读取标准错误")?;
    let (status, (), ()) = tokio::try_join!(
        async { child.wait().await.map_err(|e| e.to_string()) },
        stream_output(stdout, on_output),
        stream_output(stderr, on_output),
    )?;
    if !status.success() {
        return Err(format!("fs 命令执行失败：{status}"));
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

#[cfg(test)]
#[path = "../tests/fs_update.rs"]
mod tests;
