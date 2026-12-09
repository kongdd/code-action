use code_action_core::store::Shortcut;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::collections::{HashMap, HashSet};
use tokio::{runtime::Handle, sync::mpsc::UnboundedSender};

use crate::{desktop::Event, shortcuts::action_label};

#[derive(Clone)]
struct Binding {
    key: HotKey,
    shortcut: Shortcut,
}

fn prepare(shortcuts: &[Shortcut]) -> Result<Vec<Binding>, String> {
    let (mut ids, mut keys) = (HashSet::new(), HashSet::new());
    shortcuts
        .iter()
        .filter(|shortcut| shortcut.is_active())
        .map(|shortcut| {
            if shortcut.id.is_empty() || !ids.insert(&shortcut.id) {
                return Err("快捷键标识缺失或重复".into());
            }
            if action_label(&shortcut.action).is_none() {
                return Err(format!("不支持的快捷键动作：{}", shortcut.action));
            }
            let accelerator = shortcut.accelerator.trim();
            let key = accelerator
                .parse::<HotKey>()
                .map_err(|error| format!("快捷键 {accelerator} 无效：{error}"))?;
            if !keys.insert(key.id()) {
                return Err(format!("快捷键 {accelerator} 重复"));
            }
            Ok(Binding { key, shortcut: shortcut.clone() })
        })
        .collect()
}

pub struct GlobalKeys(Backend);

enum Backend {
    Native(Native),
    #[cfg(target_os = "linux")]
    Wayland(tokio::sync::watch::Sender<Vec<Binding>>),
    Unavailable(String),
}

impl GlobalKeys {
    pub fn new(runtime: &Handle, wayland: bool, sender: UnboundedSender<Event>) -> Self {
        #[cfg(target_os = "linux")]
        if wayland {
            let (tx, rx) = tokio::sync::watch::channel(Vec::new());
            runtime.spawn(wayland_portal(rx, sender));
            return Self(Backend::Wayland(tx));
        }
        let _ = (runtime, wayland);
        let backend = match GlobalHotKeyManager::new() {
            Ok(manager) => {
                GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
                    if event.state == HotKeyState::Pressed {
                        let _ = sender.send(Event::HotKey(event.id));
                    }
                }));
                Backend::Native(Native { manager, bindings: HashMap::new() })
            }
            Err(error) => Backend::Unavailable(error.to_string()),
        };
        Self(backend)
    }

    pub fn apply(&mut self, shortcuts: &[Shortcut]) -> Result<String, String> {
        let bindings = prepare(shortcuts)?;
        let message = match &mut self.0 {
            Backend::Native(native) => {
                let count = bindings.len();
                native.apply(bindings)?;
                format!("已注册 {count} 组全局快捷键")
            }
            #[cfg(target_os = "linux")]
            Backend::Wayland(tx) => {
                let empty = bindings.is_empty();
                tx.send(bindings).map_err(|error| error.to_string())?;
                if empty {
                    "全局快捷键已停用"
                } else {
                    "等待桌面环境注册全局快捷键…"
                }
                .into()
            }
            Backend::Unavailable(error) => return Err(error.clone()),
        };
        Ok(message)
    }

    pub fn get(&self, id: u32) -> Option<Shortcut> {
        match &self.0 {
            Backend::Native(native) => {
                native.bindings.get(&id).map(|binding| binding.shortcut.clone())
            }
            _ => None,
        }
    }
}

struct Native {
    manager: GlobalHotKeyManager,
    bindings: HashMap<u32, Binding>,
}

impl Native {
    fn apply(&mut self, bindings: Vec<Binding>) -> Result<(), String> {
        let mut added = Vec::new();
        for binding in &bindings {
            if self.bindings.contains_key(&binding.key.id()) {
                continue;
            }
            if let Err(error) = self.manager.register(binding.key) {
                let _ = self.manager.unregister_all(&added);
                return Err(format!("快捷键 {} 注册失败：{error}", binding.shortcut.accelerator));
            }
            added.push(binding.key);
        }
        let next: HashMap<_, _> =
            bindings.into_iter().map(|binding| (binding.key.id(), binding)).collect();
        let mut removed = Vec::new();
        for (&id, binding) in &self.bindings {
            if next.contains_key(&id) {
                continue;
            }
            if let Err(error) = self.manager.unregister(binding.key) {
                let _ = self.manager.unregister_all(&added);
                let _ = self.manager.register_all(&removed);
                return Err(format!("无法注销快捷键 {}：{error}", binding.shortcut.accelerator));
            }
            removed.push(binding.key);
        }
        self.bindings = next;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
async fn wayland_portal(
    mut config: tokio::sync::watch::Receiver<Vec<Binding>>,
    sender: UnboundedSender<Event>,
) {
    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
    use futures_util::StreamExt as _;

    if let Ok(app_id) = crate::desktop::APP_ID.parse() {
        // Older portals may not expose the host app registry.
        let _ = ashpd::register_host_app(app_id).await;
    }
    loop {
        let bindings = config.borrow_and_update().clone();
        let mut reconfigured = false;
        if !bindings.is_empty() {
            let result = async {
                let portal = GlobalShortcuts::new().await?;
                let session = portal.create_session(Default::default()).await?;
                let result = async {
                    let mut activated = Box::pin(portal.receive_activated().await?);
                    let shortcuts: Vec<_> = bindings.iter().map(|binding| {
                        let shortcut = &binding.shortcut;
                        let description = action_label(&shortcut.action).unwrap_or("Code Action");
                        NewShortcut::new(format!("code-action-{}", shortcut.id), description)
                            .preferred_trigger(portal_trigger(binding.key).as_deref())
                    }).collect();
                    let response = portal.bind_shortcuts(&session, &shortcuts, None, Default::default()).await?.response()?;
                    let count = response.shortcuts().len();
                    let message = format!("Wayland 已注册 {count}/{} 组全局快捷键", shortcuts.len());
                    let status = if count == 0 { Err(message) } else { Ok(message) };
                    let _ = sender.send(Event::KeyStatus(status));
                    loop {
                        tokio::select! {
                            changed = config.changed() => {
                                reconfigured = changed.is_ok();
                                break;
                            }
                            event = activated.next() => {
                                let Some(event) = event else { break };
                                let id = event.shortcut_id().strip_prefix("code-action-");
                                if let Some(binding) = bindings.iter().find(|binding| Some(binding.shortcut.id.as_str()) == id) {
                                    let _ = sender.send(Event::PortalKey(binding.shortcut.clone()));
                                }
                            }
                        }
                    }
                    Ok::<_, ashpd::Error>(())
                }.await;
                let _ = session.close().await;
                result
            }.await;
            if let Err(error) = result {
                let message = format!("Wayland 全局快捷键不可用：{error}");
                let _ = sender.send(Event::KeyStatus(Err(message)));
            }
        }
        if !reconfigured && config.changed().await.is_err() {
            break;
        }
    }
}

#[cfg(target_os = "linux")]
fn portal_trigger(hotkey: HotKey) -> Option<String> {
    use global_hotkey::hotkey::Modifiers;
    let key = hotkey.key.to_string();
    let key = match key.as_str() {
        "Space" => "space",
        "Enter" => "Return",
        "Backspace" => "BackSpace",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        "PageUp" => "Page_Up",
        "PageDown" => "Page_Down",
        "Tab" | "Escape" | "Home" | "End" | "Insert" | "Delete" => &key,
        _ if key.starts_with('F') && key[1..].parse::<u8>().is_ok() => &key,
        _ => key.strip_prefix("Key").or_else(|| key.strip_prefix("Digit"))?,
    };
    let modifiers = [
        (Modifiers::CONTROL, "CTRL"),
        (Modifiers::ALT, "ALT"),
        (Modifiers::SHIFT, "SHIFT"),
        (Modifiers::META, "LOGO"),
    ];
    Some(
        modifiers
            .into_iter()
            .filter_map(|(bit, name)| hotkey.mods.contains(bit).then_some(name))
            .chain([key])
            .collect::<Vec<_>>()
            .join("+"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_chords_are_rejected_before_registration() {
        let first = Shortcut { id: "a".into(), accelerator: "Ctrl+E".into(), ..Default::default() };
        let second =
            Shortcut { id: "b".into(), accelerator: "Control+KeyE".into(), ..Default::default() };
        assert!(prepare(&[first.clone(), second.clone()]).is_err());
        assert_eq!(prepare(&[first, Shortcut { enabled: false, ..second }]).unwrap().len(), 1);
    }
}
