use code_action_core::{actions::Action, store::Shortcut};
use global_hotkey::hotkey::HotKey;
use gpui::{
    App, Context, Div, FocusHandle, KeyBinding, KeyDownEvent, Keystroke, Window, div, prelude::*,
    px, rgb,
};
use gpui_component::{
    checkbox::Checkbox,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    desktop,
    launcher::{ItemCommand, Launcher},
    ui::Palette,
};

pub const ACTIONS: &[(&str, &str)] = &[
    ("toggle", "显示 / 隐藏窗口"),
    ("vscode", "vsc_action"),
    ("zed", "zed_action"),
    ("fs", "fs_action"),
    #[cfg(target_os = "macos")]
    ("clipboard-vscode", "用 VSCode 打开剪贴板路径"),
    #[cfg(target_os = "macos")]
    ("clipboard-zed", "用 Zed 打开剪贴板路径"),
];

pub const PRIMARY: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
pub const SEARCH_CONTEXT: &str = "CodeActionSearch";

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = code_action, no_json)]
pub(crate) enum SearchKey {
    Move(isize),
    Open,
    OpenRow(usize),
    Pin,
    Minimize,
}

pub fn bind_keys(cx: &mut App) {
    use SearchKey::*;
    // Scope these bindings to the search input, leaving settings and IME editing alone.
    let context = Some("CodeActionSearch > Input");
    let (pin, numbers) = if cfg!(target_os = "macos") {
        (
            "cmd-enter",
            ["cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9"],
        )
    } else {
        (
            "ctrl-enter",
            [
                "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
                "ctrl-9",
            ],
        )
    };
    cx.bind_keys(
        [
            KeyBinding::new("up", Move(-1), context),
            KeyBinding::new("down", Move(1), context),
            KeyBinding::new("pageup", Move(-10), context),
            KeyBinding::new("pagedown", Move(10), context),
            KeyBinding::new("enter", Open, context),
            KeyBinding::new(pin, Pin, context),
            KeyBinding::new("escape", Minimize, context),
        ]
        .into_iter()
        .chain(
            numbers
                .into_iter()
                .enumerate()
                .map(|(i, key)| KeyBinding::new(key, OpenRow(i), context)),
        ),
    );
}

impl Launcher {
    pub(crate) fn on_search_key(
        &mut self,
        key: &SearchKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.query.read(cx).is_composing() {
            cx.propagate();
            return;
        }
        let open = ItemCommand::Open(Action::Default);
        match *key {
            SearchKey::Move(delta) => self.select(self.selected.saturating_add_signed(delta), cx),
            SearchKey::Open => self.item_command(self.selected, open, window, cx),
            SearchKey::OpenRow(index) => self.item_command(index, open, window, cx),
            SearchKey::Pin => self.item_command(self.selected, ItemCommand::Pin, window, cx),
            SearchKey::Minimize => self.minimize(window, cx),
        }
    }
}

pub struct Editor {
    shortcuts: Vec<Shortcut>,
    recording: Option<usize>,
    focus: FocusHandle,
}

impl Editor {
    pub fn new(shortcuts: &[Shortcut], cx: &App) -> Self {
        Self { shortcuts: shortcuts.to_vec(), recording: None, focus: cx.focus_handle() }
    }

    pub fn render(&self, launcher: &Launcher, colors: Palette, cx: &mut Context<Launcher>) -> Div {
        let (message, error) = &launcher.shortcut_status;
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(record))
            .children(
                self.shortcuts
                    .iter()
                    .enumerate()
                    .map(|(i, shortcut)| self.row(i, shortcut, colors, cx)),
            )
            .child(
                div().flex().gap_2().child(
                    colors
                        .button("add-shortcut", "＋ 新增")
                        .h(px(36.))
                        .border_1()
                        .border_color(colors.accent)
                        .text_color(colors.accent)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(editor) = editor(this) {
                                let id = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_nanos();
                                editor.shortcuts.push(Shortcut {
                                    id: format!("custom-{id}"),
                                    action: "fs".into(),
                                    ..Default::default()
                                });
                                save(this, cx);
                            }
                        })),
                ),
            )
            .child(colors.hint(
                "修改立即生效。点击组合键录制，Esc 取消。若组合键被系统拦截，请先停用旧绑定。",
            ))
            .child(colors.hint(message.clone()).when(*error, |div| div.text_color(rgb(0xd1453b))))
    }

    fn row(
        &self,
        i: usize,
        shortcut: &Shortcut,
        colors: Palette,
        cx: &mut Context<Launcher>,
    ) -> Div {
        let recording = self.recording == Some(i);
        let accelerator = if recording {
            "请按下组合键…"
        } else if shortcut.accelerator.is_empty() {
            "点击录制"
        } else {
            &shortcut.accelerator
        };
        let action = shortcut.action.clone();
        let label = ACTIONS
            .iter()
            .find(|(id, _)| *id == action)
            .map(|(_, label)| *label)
            .unwrap_or(&action);
        let weak = cx.weak_entity();
        let actions = colors
            .button(("shortcut-action", i), label.to_owned())
            .h(px(24.))
            .dropdown_caret(true)
            .border_1()
            .border_color(colors.border)
            .dropdown_menu(move |mut menu, _, _| {
                for &(id, label) in ACTIONS {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(id == action).on_click(
                        move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if let Some(shortcut) =
                                    editor(this).and_then(|editor| editor.shortcuts.get_mut(i))
                                {
                                    shortcut.action = id.into();
                                    save(this, cx);
                                }
                            });
                        },
                    ));
                }
                menu
            });
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                colors
                    .button(("record-shortcut", i), accelerator.to_owned())
                    .w(px(200.))
                    .h(px(36.))
                    .border_1()
                    .border_color(if recording { rgb(0xd1453b).into() } else { colors.border })
                    .text_color(colors.accent)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(editor) = editor(this) {
                            editor.recording = Some(i);
                            editor.focus.focus(window, cx);
                            cx.notify();
                        }
                    })),
            )
            .child(div().flex_1().min_w_0().child(actions))
            .when(matches!(shortcut.action.as_str(), "vscode" | "zed" | "fs"), |row| {
                row.child(
                    Checkbox::new(("shortcut-copy", i))
                        .label("自动复制")
                        .checked(shortcut.auto_copy)
                        .on_click(cx.listener(move |this, checked, _, cx| {
                            if let Some(shortcut) =
                                editor(this).and_then(|editor| editor.shortcuts.get_mut(i))
                            {
                                shortcut.auto_copy = *checked;
                                save(this, cx);
                            }
                        })),
                )
            })
            .child(Switch::new(("shortcut-enabled", i)).checked(shortcut.enabled).on_click(
                cx.listener(move |this, checked, _, cx| {
                    if let Some(shortcut) =
                        editor(this).and_then(|editor| editor.shortcuts.get_mut(i))
                    {
                        shortcut.enabled = *checked;
                        save(this, cx);
                    }
                }),
            ))
            .child(colors.button(("remove-shortcut", i), "🗑").tooltip("删除快捷键").on_click(
                cx.listener(move |this, _, _, cx| {
                    if let Some(editor) = editor(this) {
                        editor.shortcuts.remove(i);
                        editor.recording = None;
                        save(this, cx);
                    }
                }),
            ))
    }
}

fn editor(launcher: &mut Launcher) -> Option<&mut Editor> {
    launcher.settings.as_mut().map(|settings| &mut settings.shortcuts)
}

fn record(
    this: &mut Launcher,
    event: &KeyDownEvent,
    window: &mut Window,
    cx: &mut Context<Launcher>,
) {
    let Some(editor) = editor(this) else { return };
    let Some(index) = editor.recording else { return };
    if !editor.focus.is_focused(window) {
        return;
    }
    if event.keystroke.key == "escape" {
        editor.recording = None;
    } else if let Some(accelerator) = accelerator(&event.keystroke) {
        editor.shortcuts[index].accelerator = accelerator;
        editor.recording = None;
        save(this, cx);
    }
    cx.stop_propagation();
    window.prevent_default();
    cx.notify();
}

fn accelerator(keystroke: &Keystroke) -> Option<String> {
    let modifiers = keystroke.modifiers;
    let mut parts = vec![];
    if modifiers.platform {
        parts.push(if cfg!(target_os = "macos") { "Command" } else { "Super" });
    }
    if modifiers.control {
        parts.push("Control");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    if modifiers.shift {
        parts.push("Shift");
    }
    if parts.is_empty() {
        return None;
    }
    let key = match keystroke.key.as_str() {
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        " " => "Space",
        key => key,
    }
    .to_ascii_uppercase();
    parts.push(&key);
    let chord = parts.join("+");
    chord.parse::<HotKey>().ok().map(|_| chord)
}

fn save(this: &mut Launcher, cx: &mut Context<Launcher>) {
    let Some(shortcuts) = editor(this).map(|editor| editor.shortcuts.clone()) else { return };
    match desktop::configure(&shortcuts, cx) {
        Ok(message) => {
            let old = std::mem::replace(&mut this.store.settings.shortcuts, shortcuts);
            match this.save() {
                Ok(()) => this.shortcut_status = (message, false),
                Err(error) => {
                    this.store.settings.shortcuts = old;
                    let _ = desktop::configure(&this.store.settings.shortcuts, cx);
                    this.shortcut_status = (error, true);
                }
            }
        }
        Err(error) => this.shortcut_status = (error, true),
    }
    if this.shortcut_status.1 {
        let restored = this.store.settings.shortcuts.clone();
        if let Some(editor) = editor(this) {
            editor.shortcuts = restored;
            editor.recording = None;
        }
    }
    cx.notify();
}
