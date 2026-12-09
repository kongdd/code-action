use code_action_core::{actions::Action, store::Shortcut};
use global_hotkey::hotkey::HotKey;
use gpui::{
    App, Context, Div, FocusHandle, KeyBinding, KeyBindingContextPredicate, KeyDownEvent,
    Keystroke, Window, div, prelude::*, px, rgb,
};
use gpui_component::{
    StyledExt as _,
    checkbox::Checkbox,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
};
use std::{
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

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

pub(crate) fn action_label(action: &str) -> Option<&'static str> {
    ACTIONS.iter().find_map(|&(id, label)| (id == action).then_some(label))
}

pub const PRIMARY: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
pub const SEARCH_CONTEXT: &str = "CodeActionSearch";
pub(crate) const NUMBER_KEY_COUNT: usize = 10;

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
    let context = "CodeActionSearch > Input";
    let predicate = Rc::new(KeyBindingContextPredicate::parse(context).unwrap());
    let (modifier, pin) =
        if cfg!(target_os = "macos") { ("cmd", "cmd-enter") } else { ("ctrl", "ctrl-enter") };
    let numbers: [_; NUMBER_KEY_COUNT] = std::array::from_fn(|slot| {
        KeyBinding::load(
            &format!("{modifier}-{slot}"),
            Box::new(OpenRow(slot)),
            Some(predicate.clone()),
            false,
            None,
            cx,
        )
        .expect("valid numeric search shortcut")
    });
    let context = Some(context);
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
        .chain(numbers),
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
            SearchKey::OpenRow(slot) => {
                if let Some(index) = self.shortcut_rows().nth(slot) {
                    self.item_command(index, open, window, cx);
                }
            }
            SearchKey::Pin => self.item_command(self.selected, ItemCommand::Pin, window, cx),
            SearchKey::Minimize => self.minimize(window, cx),
        }
    }
}

pub struct Editor {
    recording: Option<usize>,
    focus: FocusHandle,
}

impl Editor {
    pub fn new(cx: &App) -> Self {
        Self { recording: None, focus: cx.focus_handle() }
    }

    pub fn render(&self, launcher: &Launcher, colors: Palette, cx: &mut Context<Launcher>) -> Div {
        let status = &launcher.shortcut_status;
        let message = status.as_ref().unwrap_or_else(|error| error);
        let shortcuts = &launcher.store.settings.shortcuts;
        div()
            .v_flex()
            .gap(px(10.))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(record))
            .children(
                shortcuts.iter().enumerate().map(|(i, shortcut)| self.row(i, shortcut, colors, cx)),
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
                            update_shortcuts(this, cx, |shortcuts| {
                                let id = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_nanos();
                                shortcuts.push(Shortcut {
                                    id: format!("custom-{id}"),
                                    action: "fs".into(),
                                    ..Default::default()
                                });
                            });
                        })),
                ),
            )
            .child(colors.hint(
                "修改立即生效。点击组合键录制，Esc 取消。若组合键被系统拦截，请先停用旧绑定。",
            ))
            .child(
                colors
                    .hint(message.clone())
                    .when(status.is_err(), |div| div.text_color(rgb(0xd1453b))),
            )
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
        let label = action_label(&action).unwrap_or(&action);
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
                                edit_shortcut(this, i, cx, |item| item.action = id.into());
                            });
                        },
                    ));
                }
                menu
            });
        div()
            .h_flex()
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
                            edit_shortcut(this, i, cx, |item| item.auto_copy = *checked);
                        })),
                )
            })
            .child(Switch::new(("shortcut-enabled", i)).checked(shortcut.enabled).on_click(
                cx.listener(move |this, checked, _, cx| {
                    edit_shortcut(this, i, cx, |item| item.enabled = *checked);
                }),
            ))
            .child(colors.button(("remove-shortcut", i), "🗑").tooltip("删除快捷键").on_click(
                cx.listener(move |this, _, _, cx| {
                    if i < this.store.settings.shortcuts.len()
                        && let Some(editor) = editor(this)
                    {
                        editor.recording = None;
                        update_shortcuts(this, cx, |shortcuts| {
                            shortcuts.remove(i);
                        });
                    }
                }),
            ))
    }
}

fn editor(launcher: &mut Launcher) -> Option<&mut Editor> {
    launcher.settings.as_mut().map(|settings| &mut settings.shortcuts)
}

fn edit_shortcut(
    this: &mut Launcher, i: usize, cx: &mut Context<Launcher>, edit: impl FnOnce(&mut Shortcut),
) {
    if i < this.store.settings.shortcuts.len() {
        update_shortcuts(this, cx, |shortcuts| edit(&mut shortcuts[i]));
    }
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
        editor.recording = None;
        edit_shortcut(this, index, cx, |item| item.accelerator = accelerator);
    }
    cx.stop_propagation();
    window.prevent_default();
    cx.notify();
}

fn accelerator(keystroke: &Keystroke) -> Option<String> {
    let modifiers = keystroke.modifiers;
    let platform = if cfg!(target_os = "macos") { "Command" } else { "Super" };
    let mut parts: Vec<_> = [
        (modifiers.platform, platform),
        (modifiers.control, "Control"),
        (modifiers.alt, "Alt"),
        (modifiers.shift, "Shift"),
    ]
    .into_iter()
    .filter_map(|(pressed, name)| pressed.then_some(name))
    .collect();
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

fn update_shortcuts(
    this: &mut Launcher,
    cx: &mut Context<Launcher>,
    edit: impl FnOnce(&mut Vec<Shortcut>),
) {
    if this.settings.is_none() {
        return;
    }
    let mut shortcuts = this.store.settings.shortcuts.clone();
    edit(&mut shortcuts);
    this.shortcut_status = desktop::configure(&shortcuts, cx).and_then(|message| {
        let old = std::mem::replace(&mut this.store.settings.shortcuts, shortcuts);
        if let Err(error) = this.save() {
            this.store.settings.shortcuts = old;
            let _ = desktop::configure(&this.store.settings.shortcuts, cx);
            return Err(error);
        }
        Ok(message)
    });
    if this.shortcut_status.is_err()
        && let Some(editor) = editor(this)
    {
        editor.recording = None;
    }
    cx.notify();
}
