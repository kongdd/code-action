use code_action_core::{
    actions::{Action, Mode},
    store::Shortcut,
};
use gpui::{App, Context, Entity, Global, Window};
use tokio::{runtime::Handle, sync::mpsc};

use crate::{
    global_keys::GlobalKeys,
    launcher::{Launcher, MODES, mode_name},
    tray::{self, Command},
};

pub enum Event {
    Tray(Command),
    HotKey(u32),
    #[cfg(target_os = "linux")]
    PortalKey(Shortcut),
    #[cfg(target_os = "linux")]
    KeyStatus(String, bool),
    #[cfg(target_os = "linux")]
    TrayReady(Result<tray::Tray, String>),
}

pub const APP_ID: &str = code_action_core::store::APP_ID;

struct Desktop {
    tray: Option<tray::Tray>,
    keys: GlobalKeys,
    instance: Option<crate::instance::Instance>,
}

impl Global for Desktop {}

pub fn init(
    view: &Entity<Launcher>,
    runtime: &Handle,
    window: &Window,
    instance: crate::instance::Instance,
    mut wakeups: mpsc::UnboundedReceiver<()>,
    cx: &mut App,
) {
    let (send, mut events) = mpsc::unbounded_channel();
    let wake_sender = send.clone();
    runtime.spawn(async move {
        while wakeups.recv().await.is_some() {
            if wake_sender.send(Event::Tray(Command::Show)).is_err() {
                break;
            }
        }
    });
    let keys = GlobalKeys::new(runtime, cx.compositor_name() == "Wayland", send.clone());
    #[cfg(not(target_os = "linux"))]
    let tray = match tray::start(send) {
        Ok(tray) => Some(tray),
        Err(error) => {
            view.update(cx, |this, cx| this.report(format!("托盘不可用：{error}"), true, cx));
            None
        }
    };
    #[cfg(target_os = "linux")]
    let tray = {
        runtime.spawn(async move {
            let result = tray::start(send.clone()).await;
            let _ = send.send(Event::TrayReady(result));
        });
        None
    };
    #[cfg(target_os = "macos")]
    if tray.is_some() {
        cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
    }
    cx.set_global(Desktop { tray, keys, instance: Some(instance) });
    view.update(cx, |this, cx| {
        let result = configure(&this.store.settings.shortcuts, cx);
        this.shortcut_status = status(result);
        eprintln!("{}", this.shortcut_status.0);
        cx.notify();
    });

    let window = window.window_handle();
    let view = view.downgrade();
    cx.spawn(async move |cx| {
        while let Some(event) = events.recv().await {
            if window
                .update(cx, |_, window, cx| {
                    let _ = view.update(cx, |this, cx| dispatch(event, this, window, cx));
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
}

pub fn has_tray(cx: &App) -> bool {
    cx.try_global::<Desktop>().is_some_and(|desktop| desktop.tray.is_some())
}

pub fn configure(shortcuts: &[Shortcut], cx: &mut App) -> Result<String, String> {
    cx.global_mut::<Desktop>().keys.apply(shortcuts)
}

pub fn status(result: Result<String, String>) -> (String, bool) {
    match result {
        Ok(message) => (message, false),
        Err(error) => (error, true),
    }
}

fn dispatch(event: Event, this: &mut Launcher, window: &mut Window, cx: &mut Context<Launcher>) {
    match event {
        Event::Tray(Command::Toggle) => this.toggle(window, cx),
        Event::Tray(Command::Show) => this.show(window, cx),
        Event::Tray(Command::Settings) => {
            this.show(window, cx);
            if this.settings.is_none() {
                this.toggle_settings(window, cx);
            }
        }
        Event::Tray(Command::Restart) => {
            this.save_on_close(cx);
            // Release the instance guard before starting the replacement process.
            cx.global_mut::<Desktop>().instance.take();
            cx.restart();
        }
        Event::Tray(Command::Quit) => {
            this.save_on_close(cx);
            cx.quit();
        }
        Event::HotKey(id) => {
            if let Some(shortcut) = cx.global::<Desktop>().keys.get(id) {
                trigger(shortcut, this, window, cx);
            }
        }
        #[cfg(target_os = "linux")]
        Event::PortalKey(shortcut) => trigger(shortcut, this, window, cx),
        #[cfg(target_os = "linux")]
        Event::KeyStatus(message, error) => {
            this.shortcut_status = (message, error);
            cx.notify();
        }
        #[cfg(target_os = "linux")]
        Event::TrayReady(result) => match result {
            Ok(tray) => {
                cx.global_mut::<Desktop>().tray = Some(tray);
                cx.notify();
            }
            Err(error) => this.report(format!("托盘不可用：{error}"), true, cx),
        },
    }
}

fn trigger(
    shortcut: Shortcut,
    this: &mut Launcher,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) {
    let clipboard = match shortcut.action.as_str() {
        "clipboard-vscode" => Some(Action::Vscode),
        "clipboard-zed" => Some(Action::Zed),
        _ => None,
    };
    if let Some(action) = clipboard {
        this.open_clipboard(action, window, cx);
        return;
    }
    if shortcut.action == "toggle" {
        this.toggle(window, cx);
        return;
    }
    if let Some(mode) = MODES.into_iter().find(|mode: &Mode| mode_name(*mode).0 == shortcut.action)
    {
        this.activate(window, cx);
        this.change_mode(mode, window, cx);
        this.select_query(window, cx);
        this.auto_copy = shortcut.auto_copy;
    }
}
