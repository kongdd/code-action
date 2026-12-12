#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod desktop;
mod global_keys;
mod icons;
mod index;
mod instance;
mod launcher;
mod results;
mod settings;
mod shortcuts;
mod tray;
mod ui;

use gpui::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
use tokio::runtime::Runtime;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = Runtime::new()?;
    let handle = runtime.handle().clone();
    let config = code_action_core::store::config_path().ok_or("无法定位配置目录")?;
    let (send, events) = tokio::sync::mpsc::unbounded_channel();
    let wake_sender = send.clone();
    let Some(instance) = instance::Instance::start(&config, &handle, move || {
        wake_sender.send(desktop::Event::Tray(tray::Command::Show)).is_ok()
    })?
    else {
        return Ok(());
    };
    gpui_platform::application().with_assets(icons::Icons).run(move |cx: &mut App| {
        gpui_component::init(cx);
        results::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(900.), px(620.)), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        match cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(600.), px(360.))),
                titlebar: None,
                app_id: Some(desktop::APP_ID.into()),
                ..Default::default()
            },
            |window, cx| {
                let launcher = cx.new(|cx| launcher::Launcher::new(handle.clone(), window, cx));
                desktop::init(&launcher, &handle, window, instance, send, events, cx);
                cx.new(|cx| Root::new(launcher, window, cx))
            },
        ) {
            Ok(_) => cx.activate(true),
            Err(error) => {
                eprintln!("无法创建 Code Action 窗口：{error}");
                cx.quit();
            }
        }
    });
    Ok(())
}
