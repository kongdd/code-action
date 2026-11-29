#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use code_action_core::{
    actions::{self, Action, Mode},
    history,
    store::{config_path, Preferences, Settings, Shortcut, Storage, Store},
};
use serde::Serialize;
use std::{fs, io, path::Path, sync::Mutex};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    Emitter, Manager, State,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut as Hotkey, ShortcutState};
use tokio::io::{AsyncRead, AsyncReadExt};

type AppState = Mutex<Storage>;

/// 窗口是否曾获得过焦点：启动时可能立即收到失焦事件，此时不应隐藏。
static FOCUSED_ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 快捷键触发时通知前端的载荷。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShortcutPayload {
    /// vscode / zed / fs，空表示仅切换窗口显隐
    mode: String,
    auto_copy: bool,
}

/// 隐藏 macOS 的红绿灯按钮，界面只保留自绘顶栏。
#[cfg(target_os = "macos")]
fn hide_traffic_lights(window: &tauri::WebviewWindow) {
    use objc2::{msg_send, runtime::AnyObject};
    let Ok(ptr) = window.ns_window() else { return };
    let ns_window = unsafe { &*(ptr as *const AnyObject) };
    // NSWindowButton：关闭 0、最小化 1、缩放 2。
    for button in [0usize, 1, 2] {
        let button: *mut AnyObject = unsafe { msg_send![ns_window, standardWindowButton: button] };
        if !button.is_null() {
            unsafe { let _: () = msg_send![button, setHidden: true]; }
        }
    }
}

/// 显示搜索窗口。
fn show(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// 隐藏搜索窗口。
fn hide(app: &tauri::AppHandle) {
    FOCUSED_ONCE.store(false, std::sync::atomic::Ordering::Relaxed);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.hide();
    }
}

/// 切换窗口显隐。
fn toggle(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if window.is_visible().unwrap_or(false) {
            hide(app);
        } else {
            show(app);
        }
    }
}

/// 校验并注册全部快捷键，先注销旧绑定以支持运行时修改。
fn apply_shortcuts(app: &tauri::AppHandle, shortcuts: &[Shortcut]) -> Result<(), String> {
    let manager = app.global_shortcut();
    manager.unregister_all().map_err(|e| e.to_string())?;
    for shortcut in shortcuts.iter().filter(|shortcut| shortcut.is_active()) {
        let accelerator = shortcut.accelerator.trim();
        // 提前解析，非法组合在此处报错而不是静默失效。
        accelerator.parse::<Hotkey>().map_err(|e| format!("快捷键 {accelerator} 无效：{e}"))?;
        let action = shortcut.action.clone();
        let auto_copy = shortcut.auto_copy;
        manager
            .on_shortcut(accelerator, move |app, _shortcut, event| {
                if event.state() != ShortcutState::Pressed {
                    return;
                }

                if action == "toggle" {
                    toggle(app);
                    return;
                }
                if let Some(editor) = match action.as_str() {
                    "clipboard-vscode" => Some(Action::Vscode),
                    "clipboard-zed" => Some(Action::Zed),
                    _ => None,
                } {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(error) = open_clipboard_path(&app, editor).await {
                            show(&app);
                            let _ = app.emit_to("main", "clipboard-error", error);
                        }
                    });
                    return;
                }
                show(app);
                let _ = app.emit_to("main", "shortcut-triggered", ShortcutPayload {
                    mode: action.clone(),
                    auto_copy,
                });
            })
            .map_err(|e| format!("快捷键 {accelerator} 注册失败：{e}"))?;
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn clipboard_path(text: &str) -> Result<&str, String> {
    let path = text.trim();
    if !std::path::Path::new(path).is_absolute() || !std::path::Path::new(path).exists() {
        return Err("剪贴板不是有效的本地绝对路径".into());
    }
    Ok(path)
}

#[cfg(target_os = "macos")]
async fn open_clipboard_path(app: &tauri::AppHandle, action: Action) -> Result<(), String> {
    let output = actions::command("/usr/bin/pbpaste").output().await.map_err(|e| e.to_string())?;
    if !output.status.success() { return Err("读取剪贴板失败".into()); }
    let text = String::from_utf8(output.stdout).map_err(|_| "剪贴板不是有效文本")?;
    let path = clipboard_path(&text)?;
    let settings = app.state::<AppState>().lock().map_err(|e| e.to_string())?.data.settings.clone();
    actions::open(&settings, action, path).await
}

#[cfg(not(target_os = "macos"))]
async fn open_clipboard_path(_app: &tauri::AppHandle, _action: Action) -> Result<(), String> {
    Err("剪贴板路径快捷键目前仅支持 macOS".into())
}

#[tauri::command]
fn load_store(state: State<'_, AppState>) -> Result<Store, String> {
    Ok(state.lock().map_err(|e| e.to_string())?.data.clone())
}

#[tauri::command]
fn save_settings(settings: Settings, state: State<'_, AppState>) -> Result<(), String> {
    if [&settings.code, &settings.zed, &settings.fs_binary]
        .iter().any(|value| value.trim().is_empty()) {
        return Err("可执行文件不能为空".into());
    }
    validate_nas_settings(&settings)?;
    let mut storage = state.lock().map_err(|e| e.to_string())?;
    let data = Store { settings, ..storage.data.clone() };
    storage.save(data)
}

#[tauri::command]
fn save_preferences(preferences: Preferences, state: State<'_, AppState>) -> Result<(), String> {
    let mut storage = state.lock().map_err(|e| e.to_string())?;
    let data = Store { preferences, ..storage.data.clone() };
    storage.save(data)
}

/// 保存并立即注册快捷键，失败时回滚到原有绑定。
#[tauri::command]
fn save_shortcuts(app: tauri::AppHandle, shortcuts: Vec<Shortcut>, state: State<'_, AppState>) -> Result<(), String> {
    let mut storage = state.lock().map_err(|e| e.to_string())?;
    let previous = storage.data.settings.shortcuts.clone();
    let mut settings = storage.data.settings.clone();
    settings.shortcuts = shortcuts;
    let data = Store { settings: settings.clone(), ..storage.data.clone() };
    // 注册与落盘均成功才提交；任一步失败都保留原配置及绑定。
    let result = apply_shortcuts(&app, &settings.shortcuts).and_then(|_| storage.save(data));
    if result.is_err() {
        let _ = apply_shortcuts(&app, &previous);
    }
    result
}

/// 取消上一次尚未结束的 fs 检索：新请求开始时丢弃旧进程。
#[derive(Default)]
struct FsCancel(Mutex<Option<tokio::sync::oneshot::Sender<()>>>);

impl FsCancel {
    fn begin(&self) -> tokio::sync::oneshot::Receiver<()> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        if let Ok(mut slot) = self.0.lock() {
            if let Some(previous) = slot.take() { let _ = previous.send(()); }
            *slot = Some(sender);
        }
        receiver
    }
}

#[tauri::command]
async fn search(
    mode: Mode, query: String, state: State<'_, AppState>, cancel: State<'_, FsCancel>,
) -> Result<Vec<history::Item>, String> {
    let data = state.lock().map_err(|e| e.to_string())?.data.clone();
    let receiver = matches!(mode, Mode::Fs).then(|| cancel.begin());
    code_action_core::search(&data, mode, &query, receiver).await
}

async fn stream_fs_output(mut stream: impl AsyncRead + Unpin, app: tauri::AppHandle) -> Result<(), String> {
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
            let output = String::from_utf8_lossy(&pending[..end]).into_owned();
            let _ = app.emit("fs-update-output", output);
            pending.drain(..end);
        }
        if n == 0 { return Ok(()); }
    }
}

fn validate_nas_settings(settings: &Settings) -> Result<(), String> {
    let host = &settings.nas_host;
    if host.is_empty() || host.starts_with('-') || host.chars().any(char::is_whitespace)
        || settings.nas_database_dir.trim().is_empty() || settings.fs_search_config.trim().is_empty() {
        return Err("NAS 主机、数据库源目录和搜索配置须有效且不能为空".into());
    }
    Ok(())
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

async fn run_fs_update(command: &mut tokio::process::Command, app: &tauri::AppHandle) -> Result<(), String> {
    let mut child = command.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
        .kill_on_drop(true).spawn().map_err(|e| format!("无法启动数据库更新：{e}"))?;
    let stdout = child.stdout.take().ok_or("无法读取标准输出")?;
    let stderr = child.stderr.take().ok_or("无法读取标准错误")?;
    let (status, (), ()) = tokio::try_join!(
        async { child.wait().await.map_err(|e| e.to_string()) },
        stream_fs_output(stdout, app.clone()),
        stream_fs_output(stderr, app.clone()),
    )?;
    if !status.success() { return Err(format!("数据库更新失败：{status}")); }
    Ok(())
}

#[tauri::command]
async fn update_fs_database(target: String, app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let settings = state.lock().map_err(|e| e.to_string())?.data.settings.clone();
    let mut fs = actions::command(&settings.fs_binary);
    match target.as_str() {
        "local" => run_fs_update(fs.args(["updatedb", "update"]), &app).await,
        "nas" => {
            validate_nas_settings(&settings)?;
            let destination = app.path().home_dir().map_err(|e| e.to_string())?.join(".config/fs");
            let mut ssh = actions::command("ssh");
            run_fs_update(ssh.args([
                "-o", "BatchMode=yes", &settings.nas_host,
                "PATH=\"$HOME/.cargo/bin:$HOME/.local/bin:$PATH\" fs updatedb update",
            ]), &app).await?;
            let source = settings.nas_database_dir;
            tauri::async_runtime::spawn_blocking(move || copy_fs_databases(Path::new(&source), &destination))
                .await.map_err(|e| e.to_string())?
                .map_err(|e| format!("同步 NAS 数据库失败：{e}"))?;
            run_fs_update(fs.args(["config", "set", "locate", &settings.fs_search_config]), &app).await
        }
        _ => Err(format!("无效的更新目标：{target}")),
    }
}

#[tauri::command]
async fn remove_history(path: String, state: State<'_, AppState>) -> Result<(), String> {
    let settings = state.lock().map_err(|e| e.to_string())?.data.settings.clone();
    tauri::async_runtime::spawn_blocking(move || history::remove(&settings, &path))
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn open_item(action: Action, mode: Mode, path: String, state: State<'_, AppState>) -> Result<(), String> {
    let settings = state.lock().map_err(|e| e.to_string())?.data.settings.clone();
    let action = match (action, mode) {
        (Action::Default, _) if path.starts_with("ssh://") => Action::Zed,
        (Action::Default, _) if path.starts_with("vscode-remote:") => Action::Vscode,
        (Action::Default, Mode::Vscode) => Action::Vscode,
        (Action::Default, Mode::Zed) => Action::Zed,
        (action, _) => action,
    };
    actions::open(&settings, action, &path).await
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    actions::copy(&text)
}

#[tauri::command]
fn copy_file(path: String) -> Result<(), String> {
    actions::copy_file(&path)
}

#[tauri::command]
fn cut_file(path: String) -> Result<(), String> {
    actions::cut_file(&path)
}

#[tauri::command]
fn clipboard_cut_path() -> Option<String> {
    #[cfg(target_os = "macos")]
    { actions::clipboard_cut_path() }
    #[cfg(not(target_os = "macos"))]
    { None }
}

#[tauri::command]
fn hide_window(window: tauri::WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            // 二次启动时把窗口带回前台，并让前端重置查询与模式。
            show(app);
            let _ = app.emit_to("main", "launcher-show", ());
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            load_store, save_settings, save_preferences, save_shortcuts, search, open_item, copy_text, copy_file, cut_file, clipboard_cut_path, remove_history,
            hide_window, update_fs_database,
        ])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let config = app.path().app_config_dir()?.join("config.json");
            debug_assert_eq!(config_path().as_ref(), Some(&config));
            let storage = Storage::load(config).map_err(std::io::Error::other)?;
            app.manage(Mutex::new(storage));
            app.manage(FsCancel::default());

            let show_item = MenuItem::with_id(app, "show", "显示", true, None::<&str>)?;
            let settings_item = MenuItem::with_id(app, "settings", "设置", true, None::<&str>)?;
            let restart_item = MenuItem::with_id(app, "restart", "重启", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &settings_item, &restart_item, &quit_item])?;
            let mut tray = TrayIconBuilder::new()
                .tooltip("Code Action")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show(app),
                    "settings" => {
                        show(app);
                        let _ = app.emit_to("main", "open-settings", ());
                    }
                    "restart" => app.restart(),
                    "quit" => app.exit(0),
                    _ => (),
                })
                .on_tray_icon_event(|tray, event| {
                    // 左键点击托盘图标切换窗口显隐。
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event {
                        toggle(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            #[cfg(target_os = "macos")]
            if let Some(window) = app.get_webview_window("main") {
                hide_traffic_lights(&window);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::Focused(true) => {
                FOCUSED_ONCE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            tauri::WindowEvent::Focused(false) => {
                if FOCUSED_ONCE.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    hide(window.app_handle());
                }
            }
            tauri::WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                hide(window.app_handle());
            }
            _ => (),
        })
        .build(tauri::generate_context!())
        .expect("Code Action 启动失败")
        .run(|app, event| {
            // AppKit 在 Ready 之后才允许窗口成为主窗口，此处显示才能正常获得焦点。
            if let tauri::RunEvent::Ready = event {
                // 全局快捷键需在事件循环就绪后注册，否则系统不投递按键。
                let shortcuts = app
                    .state::<AppState>()
                    .lock()
                    .map(|state| state.data.settings.shortcuts.clone())
                    .unwrap_or_default();
                if let Err(error) = apply_shortcuts(app, &shortcuts) {
                    eprintln!("快捷键注册失败：{error}");
                } else {
                    let count = shortcuts.iter().filter(|shortcut| shortcut.is_active()).count();
                    eprintln!("已注册 {count} 组全局快捷键");
                }

                show(app);
            }
        });
}

#[cfg(test)]
#[path = "../tests/app.rs"]
mod tests;
