use crate::{history::Item, store::Settings};
use serde::Deserialize;
use std::{path::{Path, PathBuf}, process::Stdio, time::Duration};
use tokio::process::Command;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action { Default, System, Vscode, Zed, Directory, Terminal }

pub fn clipboard_shortcut_action(id: &str) -> Option<Action> {
    match id {
        "clipboard-vscode" => Some(Action::Vscode),
        "clipboard-zed" => Some(Action::Zed),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode { Vscode, Zed, Fs }

fn executable(binary: &str) -> PathBuf {
    let path = PathBuf::from(binary);
    if path.is_absolute() || path.components().count() > 1 { return path; }

    // Finder-launched applications do not inherit a login shell's PATH.
    let mut paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = dirs::home_dir() {
        paths.extend([home.join(".cargo/bin"), home.join(".local/bin")]);
        #[cfg(target_os = "macos")]
        paths.push(home.join("Applications/Visual Studio Code.app/Contents/Resources/app/bin"));
    }
    #[cfg(target_os = "macos")]
    paths.extend([
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/Applications/Visual Studio Code.app/Contents/Resources/app/bin"),
        PathBuf::from("/Applications/Zed.app/Contents/MacOS"),
    ]);
    paths.into_iter().map(|p| p.join(binary)).find(|p| p.is_file()).unwrap_or(path)
}

pub fn command(binary: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(executable(binary));
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    cmd
}

fn locate_args(query: &str) -> Vec<String> {
    let mut parts = query.split_whitespace();
    let (mut flags, mut words) = (Vec::new(), Vec::new());
    while let Some(arg) = parts.next() {
        match arg {
            "-i" => {} // 新版 fs 默认忽略大小写。
            "-c" | "--config" | "-m" | "--machine" | "-d" | "--index"
            | "--exts" | "--ext" | "--path" | "-o" | "--offset" | "-n" | "--nlimit" => {
                let Some(value) = parts.next().filter(|s| !s.starts_with('-')) else {
                    return Vec::new();
                };
                if !matches!(arg, "-n" | "--nlimit") { flags.extend([arg, value]); }
            }
            _ if arg.starts_with('-') => flags.push(arg),
            _ => words.push(arg),
        }
    }
    if words.is_empty() { return Vec::new(); }
    ["locate", "--json", "-n", "200"].into_iter().chain(flags)
        .chain(["--"]).map(str::to_owned).chain([words.join(" ")]).collect()
}

/// 搜索结果上限，与 fs locate 的 -n 参数保持一致。
pub const LIMIT: usize = 200;

/// 可取消的检索：切换关键字时旧进程会被丢弃，不会一直跑满超时。
pub async fn locate(
    settings: &Settings,
    query: &str,
    cancel: Option<tokio::sync::oneshot::Receiver<()>>,
) -> Result<Vec<Item>, String> {
    match cancel {
        Some(cancel) => tokio::select! {
            _ = cancel => Err("搜索已取消".to_owned()),
            result = run(settings, query) => result,
        },
        None => run(settings, query).await,
    }
}

async fn run(settings: &Settings, query: &str) -> Result<Vec<Item>, String> {
    let args = locate_args(query);
    if args.is_empty() { return Ok(Vec::new()); }
    let output = tokio::time::timeout(
        Duration::from_secs(3),
        command(&settings.fs_binary).args(args).kill_on_drop(true).output(),
    ).await.map_err(|_| "fs 搜索超时（3 秒）".to_owned())?
        .map_err(|e| format!("无法运行 fs，请检查安装和可执行文件路径：{e}"))?;
    if !output.status.success() {
        return Err(format!("fs 搜索失败：{}", String::from_utf8_lossy(&output.stderr)));
    }
    #[derive(Deserialize)]
    struct Found { path: String }
    let files: Vec<Found> = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("fs 返回的数据格式错误：{e}"))?;
    Ok(files.into_iter().take(LIMIT).map(|f| Item::new(f.path)).collect())
}

fn editor(binary: &str, target: &str) -> Command {
    let remote = target.starts_with("vscode-remote:");
    if target.starts_with("ssh://") {
        let cli = Path::new("/Applications/Zed.app/Contents/MacOS/cli");
        let binary = if binary == "zed" && cfg!(target_os = "macos") && cli.is_file() {
            cli.to_str().unwrap()
        } else { binary };
        let mut cmd = command(binary);
        cmd.arg(target);
        return cmd;
    }
    #[cfg(target_os = "macos")]
    if !remote {
        let app = match binary {
            "code" => Some("Visual Studio Code"),
            "zed" => Some("Zed"),
            _ => None,
        };
        if let Some(app) = app {
            let mut cmd = command("/usr/bin/open");
            cmd.args(["-a", app, "--", target]);
            return cmd;
        }
    }
    let mut cmd = command(binary);
    if remote {
        cmd.arg(if target.ends_with(".code-workspace") { "--file-uri" } else { "--folder-uri" });
        cmd.arg(target);
    } else {
        cmd.arg("--").arg(target);
    }
    cmd
}

fn open_path(target: &str) -> Command {
    #[cfg(target_os = "macos")]
    { let mut cmd = command("/usr/bin/open"); cmd.args(["--", target]); cmd }
    #[cfg(target_os = "windows")]
    { let mut cmd = command("explorer.exe"); cmd.arg(target); cmd }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    { let mut cmd = command("xdg-open"); cmd.arg(target); cmd }
}

async fn open_directory(_settings: &Settings, path: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use crate::store::DirectoryOpener;

        let (name, bundle) = match _settings.directory_opener {
            DirectoryOpener::System => ("Finder", None),
            DirectoryOpener::DirDeck => ("DirDeck", Some("/Applications/DirDeck.app")),
            DirectoryOpener::Explorer => ("Explorer.app", Some("/Applications/Explorer.app")),
        };
        // Prefer the bundle path, even without Launch Services registration.
        let app = bundle.filter(|path| Path::new(path).is_dir()).unwrap_or(name);
        let output = command("/usr/bin/open")
            .args(["-a", app, "--", path])
            .output()
            .await
            .map_err(|e| format!("无法用 {app} 打开目录：{e}"))?;
        if !output.status.success() {
            return Err(format!("无法用 {app} 打开目录：{}", String::from_utf8_lossy(&output.stderr).trim()));
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    spawn_detached(open_path(path))
}

fn terminal(settings: &Settings, dir: &str) -> Command {
    if !settings.terminal.trim().is_empty() {
        let mut cmd = command(settings.terminal.trim());
        cmd.current_dir(dir);
        return cmd;
    }
    #[cfg(target_os = "macos")]
    {
        // LaunchServices opens Terminal.app in the given folder; no shell interpolation.
        let mut cmd = command("/usr/bin/open");
        cmd.args(["-a", "Terminal"]).arg(dir);
        cmd
    }
    #[cfg(target_os = "windows")]
    { let mut cmd = command("wt.exe"); cmd.args(["-d", dir]); cmd }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    { let mut cmd = command("gnome-terminal"); cmd.args(["--working-directory", dir]); cmd }
}

/// 复制文本到系统剪贴板。Tauri 自定义协议属于非安全上下文，navigator.clipboard 不可用。
pub fn copy(text: &str) -> Result<(), String> {
    let mut errors = Vec::new();
    for binary in CLIPBOARD {
        match pipe(binary, text) {
            Ok(()) => return Ok(()),
            Err(error) => errors.push(format!("{binary}: {error}")),
        }
    }
    Err(format!("复制到剪贴板失败（{}）", errors.join("；")))
}

/// 将本地文件或目录以文件格式放入剪贴板，而非复制路径文本。
pub fn copy_file(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    if !path.is_absolute() || !path.exists() {
        return Err("目标路径不存在或不是绝对路径".into());
    }
    #[cfg(target_os = "macos")]
    {
        return write_file_to_pasteboard(&objc2_app_kit::NSPasteboard::generalPasteboard(), path, false);
    }
    #[cfg(target_os = "windows")]
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", "Add-Type -AssemblyName System.Windows.Forms; $files = New-Object System.Collections.Specialized.StringCollection; [void]$files.Add($env:COPY_FILE_PATH); [System.Windows.Forms.Clipboard]::SetFileDropList($files)"])
        .env("COPY_FILE_PATH", path).output();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let uri = url::Url::from_file_path(path).map_err(|_| "无法转换文件路径")?;
        let mut errors = Vec::new();
        for (binary, args) in [("wl-copy", &["--type", "text/uri-list"][..]), ("xclip", &["-selection", "clipboard", "-t", "text/uri-list"][..])] {
            match pipe_args(binary, args, &format!("{uri}\r\n")) {
                Ok(()) => return Ok(()),
                Err(error) => errors.push(format!("{binary}: {error}")),
            }
        }
        return Err(format!("复制文件失败（{}）", errors.join("；")));
    }
    #[cfg(target_os = "windows")]
    {
        let output = output.map_err(|e| e.to_string())?;
        if output.status.success() { Ok(()) } else {
            Err(format!("复制文件失败：{}", String::from_utf8_lossy(&output.stderr)))
        }
    }
}

#[cfg(target_os = "macos")]
fn write_file_to_pasteboard(
    board: &objc2_app_kit::NSPasteboard,
    path: &Path,
    cut: bool,
) -> Result<(), String> {
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSPasteboardItem, NSPasteboardTypeFileURL};
    use objc2_foundation::{NSArray, NSString, NSURL};

    // 直接写入 AppKit 文件剪贴板，不依赖外部脚本进程。
    let error = "无法写入系统文件剪贴板";
    let file = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    let item = if cut {
        let item = NSPasteboardItem::new();
        let url = file.absoluteString().ok_or(error)?;
        let metadata = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        let data = serde_json::to_string(&(path, file_identity(&metadata))).map_err(|e| e.to_string())?;
        if !item.setString_forType(&url, unsafe { NSPasteboardTypeFileURL })
            || !item.setString_forType(&NSString::from_str(&data), &NSString::from_str("com.code-action.cut-file"))
        {
            return Err(error.into());
        }
        ProtocolObject::from_retained(item)
    } else {
        ProtocolObject::from_retained(file)
    };
    board.clearContents();
    board.writeObjects(&NSArray::from_retained_slice(&[item])).then_some(()).ok_or_else(|| error.into())
}

#[cfg(target_os = "macos")]
type FileIdentity = ((u64, u64), Option<std::time::SystemTime>);

#[cfg(target_os = "macos")]
fn file_identity(metadata: &std::fs::Metadata) -> FileIdentity {
    use std::os::unix::fs::MetadataExt;

    ((metadata.dev(), metadata.ino()), metadata.created().ok())
}

#[cfg(target_os = "macos")]
pub struct CutFile {
    path: PathBuf,
    identity: FileIdentity,
    reference: Option<objc2::rc::Retained<objc2_foundation::NSURL>>,
}

#[cfg(target_os = "macos")]
pub fn cut_file(path: &str) -> Result<CutFile, String> {
    use objc2_app_kit::NSPasteboard;
    use objc2_foundation::{NSString, NSURL};

    let source = PathBuf::from(path);
    if !source.is_absolute() || !source.exists() {
        return Err("目标路径不存在或不是绝对路径".into());
    }
    let metadata = std::fs::symlink_metadata(&source).map_err(|e| e.to_string())?;
    let reference = NSURL::fileURLWithPath(&NSString::from_str(path)).fileReferenceURL();
    write_file_to_pasteboard(&NSPasteboard::generalPasteboard(), &source, true)?;
    Ok(CutFile { path: source, identity: file_identity(&metadata), reference })
}

#[cfg(target_os = "macos")]
impl CutFile {
    pub async fn wait_for_move(self) -> Option<(PathBuf, Option<PathBuf>)> {
        // Copying something else does not cancel a move already in progress.
        tokio::time::timeout(Duration::from_secs(30 * 60), async {
            loop {
                let moved = match tokio::fs::symlink_metadata(&self.path).await {
                    Ok(metadata) => file_identity(&metadata) != self.identity,
                    Err(error) => error.kind() == std::io::ErrorKind::NotFound,
                };
                if moved {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            let destination = objc2::rc::autoreleasepool(|_| self.destination());
            (self.path, destination)
        }).await.ok()
    }

    fn destination(&self) -> Option<PathBuf> {
        // shortcut: file references cannot identify a cross-volume destination.
        let url = self.reference.as_ref()?.filePathURL()?;
        let path = PathBuf::from(url.path()?.to_string());
        let metadata = std::fs::symlink_metadata(&path).ok()?;
        (file_identity(&metadata) == self.identity).then_some(path)
    }
}

#[cfg(target_os = "macos")]
pub fn clipboard_cut_path() -> Option<String> {
    read_cut_path(&objc2_app_kit::NSPasteboard::generalPasteboard())
}

#[cfg(target_os = "macos")]
fn read_cut_path(board: &objc2_app_kit::NSPasteboard) -> Option<String> {
    use objc2_foundation::NSString;

    let revision = board.changeCount();
    let data = board.stringForType(&NSString::from_str("com.code-action.cut-file"))?;
    let (path, identity): (String, FileIdentity) = serde_json::from_str(&data.to_string()).ok()?;
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    (file_identity(&metadata) == identity && board.changeCount() == revision).then_some(path)
}

#[cfg(target_os = "macos")]
const CLIPBOARD: &[&str] = &["pbcopy"];
#[cfg(target_os = "windows")]
const CLIPBOARD: &[&str] = &["clip"];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const CLIPBOARD: &[&str] = &["wl-copy", "xclip", "xsel"];

fn clipboard_args(binary: &str) -> &'static [&'static str] {
    match binary {
        "xclip" => &["-selection", "clipboard"],
        "xsel" => &["--clipboard", "--input"],
        _ => &[],
    }
}

fn pipe(binary: &str, text: &str) -> Result<(), String> {
    pipe_args(binary, clipboard_args(binary), text)
}

fn pipe_args(binary: &str, args: &[&str], text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command as Std, Stdio};
    #[allow(unused_mut)]
    let mut command = Std::new(binary);
    command.args(args).stdin(Stdio::piped())
        .stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    child.stdin.take().ok_or("标准输入不可用")?
        .write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err(format!("退出码 {:?}", status.code())) }
}

fn zed_ssh_target(target: &str) -> Result<String, String> {
    let rest = target.strip_prefix("vscode-remote://ssh-remote+")
        .ok_or("Zed 仅支持打开 VSCode 的 SSH 远程项目")?;
    let (authority, path) = rest.split_once('/').ok_or("无效的 SSH 远程路径")?;
    // Remote SSH may encode its authority as a hexadecimal JSON object.
    let decoded = (authority.len() % 2 == 0).then(|| {
        authority.as_bytes().chunks_exact(2).map(|pair| {
            std::str::from_utf8(pair).ok().and_then(|s| u8::from_str_radix(s, 16).ok())
        }).collect::<Option<Vec<_>>>()
    }).flatten();
    let host = decoded.as_deref().and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
        .and_then(|value| value.get("hostName")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| authority.to_owned());
    let uri = format!("ssh://{host}/{path}");
    let parsed = url::Url::parse(&uri).map_err(|_| "无效的 SSH 远程地址")?;
    if parsed.host_str().is_none() || parsed.password().is_some() || parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("无效的 SSH 远程地址".into());
    }
    Ok(uri)
}

#[cfg(any(target_os = "macos", test))]
fn clipboard_path(text: &str) -> Result<&str, String> {
    let path = text.trim();
    if !Path::new(path).is_absolute() || !Path::new(path).exists() {
        return Err("剪贴板不是有效的本地绝对路径".into());
    }
    Ok(path)
}

#[cfg(target_os = "macos")]
pub async fn read_clipboard_path() -> Result<String, String> {
    let output = command("/usr/bin/pbpaste").output().await.map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err("读取剪贴板失败".into());
    }
    let text = String::from_utf8(output.stdout).map_err(|_| "剪贴板不是有效文本")?;
    clipboard_path(&text).map(str::to_owned)
}

#[cfg(not(target_os = "macos"))]
pub async fn read_clipboard_path() -> Result<String, String> {
    Err("剪贴板路径快捷键目前仅支持 macOS".into())
}

fn resolve_action(action: Action, mode: Mode, target: &str) -> Action {
    match (action, mode) {
        (Action::Default, _) if target.starts_with("ssh://") => Action::Zed,
        (Action::Default, _) if target.starts_with("vscode-remote:") => Action::Vscode,
        (Action::Default, Mode::Vscode) => Action::Vscode,
        (Action::Default, Mode::Zed) => Action::Zed,
        (action, _) => action,
    }
}

/// 打开检索结果；默认动作优先按远程地址、其次按检索模式选择编辑器。
pub async fn open_with_mode(
    settings: &Settings,
    action: Action,
    mode: Mode,
    target: &str,
) -> Result<(), String> {
    open(settings, resolve_action(action, mode, target), target).await
}

pub async fn open(settings: &Settings, action: Action, target: &str) -> Result<(), String> {
    let remote = target.starts_with("vscode-remote:") || target.starts_with("ssh://");
    if target.starts_with("ssh://") && !matches!(action, Action::Zed) {
        return Err("Zed 远程项目只能通过 Zed 打开".into());
    }
    if !remote && (!Path::new(target).is_absolute() || !Path::new(target).exists()) {
        return Err("目标路径不存在或不是绝对路径".into());
    }
    if remote && matches!(action, Action::Default | Action::System | Action::Terminal | Action::Directory) {
        return Err("远程项目只能通过编辑器打开".into());
    }
    let cmd = match action {
        Action::Vscode => editor(&settings.code, target),
        Action::Zed if target.starts_with("vscode-remote:") => editor(&settings.zed, &zed_ssh_target(target)?),
        Action::Zed => editor(&settings.zed, target),
        #[cfg(target_os = "macos")]
        Action::Default if Path::new(target).is_dir() => return open_directory(settings, target).await,
        Action::Default | Action::System => open_path(target),
        Action::Directory | Action::Terminal => {
            let path = Path::new(target);
            let dir = if path.is_dir() { path } else { path.parent().ok_or("无法定位目录")? };
            let dir = dir.to_str().ok_or("目录编码无效")?;
            if matches!(action, Action::Directory) {
                return open_directory(settings, dir).await;
            }
            terminal(settings, dir)
        }
    };
    spawn_detached(cmd)
}

fn spawn_detached(mut cmd: Command) -> Result<(), String> {
    // No shell evaluation; all paths are passed as individual arguments.
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|e| format!("无法启动打开命令：{e}"))?;
    // 回收启动器进程，但不阻塞调用方，也不拖长编辑器的生命周期。
    tokio::spawn(async move { let _ = child.wait().await; });
    Ok(())
}

#[cfg(test)]
#[path = "../tests/actions.rs"]
mod tests;
