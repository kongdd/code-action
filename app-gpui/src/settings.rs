use code_action_core::store::{DirectoryOpener, Settings};
use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, Subscription, Task,
    Window, div, prelude::*, px,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
};

use crate::{
    launcher::{Launcher, MODES, mode_name},
    shortcuts,
    ui::{Palette, form_row},
};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Shortcuts,
    Aliases,
    General,
    Index,
}

const TABS: [(Tab, &str); 4] = [
    (Tab::Shortcuts, "全局快捷键"),
    (Tab::Aliases, "功能别名"),
    (Tab::General, "基础设置"),
    (Tab::Index, "更新索引"),
];

struct Field {
    label: &'static str,
    placeholder: &'static str,
    value: fn(&mut Settings) -> &mut String,
}

const FIELDS: [Field; 8] = [
    Field {
        label: "VSCode 数据库",
        placeholder: "留空自动检测，支持 shared storage",
        value: |s| &mut s.database,
    },
    Field { label: "fs 可执行文件", placeholder: "fs", value: |s| &mut s.fs_binary },
    Field { label: "NAS SSH 主机", placeholder: "nas", value: |s| &mut s.nas_host },
    Field { label: "NAS 数据库源目录", placeholder: "", value: |s| &mut s.nas_database_dir },
    Field {
        label: "快速搜索配置文件", placeholder: "", value: |s| &mut s.fs_search_config
    },
    Field { label: "VSCode 可执行文件", placeholder: "code", value: |s| &mut s.code },
    Field { label: "Zed 可执行文件", placeholder: "zed", value: |s| &mut s.zed },
    Field {
        label: "终端可执行文件",
        placeholder: "留空使用系统默认终端",
        value: |s| &mut s.terminal,
    },
];

pub struct SettingsView {
    tab: Tab,
    pub focus: FocusHandle,
    pub shortcuts: shortcuts::Editor,
    general: [Entity<InputState>; FIELDS.len()],
    aliases: [Entity<InputState>; MODES.len()],
    _alias_events: [Subscription; MODES.len()],
    alias_save: Option<Task<()>>,
    merge_history: bool,
    directory_opener: DirectoryOpener,
    nas_confirm: bool,
}

impl SettingsView {
    pub fn new(settings: &Settings, window: &mut Window, cx: &mut Context<Launcher>) -> Self {
        let mut draft = settings.clone();
        let mut input = |placeholder, value: String| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value))
        };
        let general =
            FIELDS.map(|field| input(field.placeholder, (field.value)(&mut draft).clone()));
        let aliases = MODES.map(|mode| {
            let key = mode_name(mode).0;
            input("留空使用默认名称", settings.aliases.get(key).cloned().unwrap_or_default())
        });
        let alias_events = std::array::from_fn(|i| {
            cx.subscribe(&aliases[i], |this, _, event, cx| match event {
                InputEvent::Change => this.schedule_alias_save(cx),
                InputEvent::Blur => this.save_aliases(cx),
                _ => {}
            })
        });
        Self {
            tab: Tab::Shortcuts,
            focus: cx.focus_handle(),
            shortcuts: shortcuts::Editor::new(&settings.shortcuts, cx),
            general,
            aliases,
            _alias_events: alias_events,
            alias_save: None,
            merge_history: settings.merge_history,
            directory_opener: settings.directory_opener,
            nas_confirm: false,
        }
    }

    pub fn render(&self, launcher: &Launcher, colors: Palette, cx: &mut Context<Launcher>) -> Div {
        let tabs =
            div().flex().gap_1().px_5().pt_3().border_b_1().border_color(colors.border).children(
                TABS.into_iter().enumerate().map(|(i, (tab, label))| {
                    let current = self.tab == tab;
                    div()
                        .border_b_2()
                        .border_color(if current { colors.accent } else { colors.surface })
                        .child(
                            colors
                                .button(("tab", i), label)
                                .px(px(14.))
                                .h(px(36.))
                                .text_color(if current { colors.accent } else { colors.muted })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(settings) = &mut this.settings {
                                        settings.tab = tab;
                                        settings.nas_confirm = false;
                                    }
                                    cx.notify();
                                })),
                        )
                }),
            );
        let panel = match self.tab {
            Tab::Shortcuts => self.shortcuts.render(launcher, colors, cx),
            Tab::Aliases => self.render_aliases(colors),
            Tab::General => self.general(colors, cx),
            Tab::Index => render_index(launcher, self.nas_confirm, colors, cx),
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    window.prevent_default();
                    this.toggle_settings(window, cx);
                }
            }))
            .child(tabs)
            .child(
                div()
                    .id(("settings-pane", self.tab as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .pt(px(18.))
                    .pb_6()
                    .child(panel),
            )
    }

    fn render_aliases(&self, colors: Palette) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(9.))
            .children(MODES.into_iter().zip(&self.aliases).map(|(mode, input)| {
                form_row(mode_name(mode).1, Input::new(input).small()).text_color(colors.muted)
            }))
            .child(colors.hint("别名会显示在顶部功能胶囊上，留空则使用默认名称。"))
    }

    fn read_aliases(
        &self,
        current: &BTreeMap<String, String>,
        cx: &App,
    ) -> BTreeMap<String, String> {
        let mut aliases = current.clone();
        for (mode, input) in MODES.into_iter().zip(&self.aliases) {
            let key = mode_name(mode).0;
            let value = input.read(cx).value();
            let value = value.trim();
            if value.is_empty() {
                aliases.remove(key);
            } else {
                aliases.insert(key.into(), value.into());
            }
        }
        aliases
    }

    fn general(&self, colors: Palette, cx: &mut Context<Launcher>) -> Div {
        let weak = cx.weak_entity();
        let current = self.directory_opener;
        let directory = colors
            .button("directory-opener", directory_label(current))
            .border_1()
            .border_color(colors.border)
            .h(px(24.))
            .dropdown_caret(cfg!(target_os = "macos"))
            .disabled(!cfg!(target_os = "macos"))
            .dropdown_menu(move |mut menu, _, _| {
                for opener in
                    [DirectoryOpener::System, DirectoryOpener::DirDeck, DirectoryOpener::Explorer]
                {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(directory_label(opener))
                            .checked(current == opener)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    if let Some(settings) = &mut this.settings {
                                        settings.directory_opener = opener;
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let fields = FIELDS
            .iter()
            .zip(&self.general)
            .map(|(field, input)| form_row(field.label, Input::new(input)));
        let mut fields = fields.collect::<Vec<_>>();
        fields.insert(FIELDS.len() - 1, form_row("打开目录", directory));
        div()
            .flex()
            .flex_col()
            .gap(px(13.))
            .child(form_row(
                "合并项目历史",
                Checkbox::new("merge-history").checked(self.merge_history).on_click(cx.listener(
                    |this, checked, _, cx| {
                        if let Some(settings) = &mut this.settings {
                            settings.merge_history = *checked;
                        }
                        cx.notify();
                    },
                )),
            ))
            .children(fields)
            .child(colors.hint("填写可执行文件名或完整路径，不附加参数。所有数据仅保存在本机。"))
            .child(save_buttons(colors, cx))
    }

    fn read_general(&self, current: &Settings, cx: &App) -> Result<Settings, String> {
        let mut result = current.clone();
        for (field, input) in FIELDS.iter().zip(&self.general) {
            *(field.value)(&mut result) = input.read(cx).value().trim().into();
        }
        result.merge_history = self.merge_history;
        result.directory_opener = self.directory_opener;
        result.validate()?;
        Ok(result)
    }
}

impl Launcher {
    fn schedule_alias_save(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &mut self.settings else { return };
        let timer = cx.background_executor().timer(Duration::from_millis(180));
        view.alias_save = Some(cx.spawn(async move |entity, cx| {
            timer.await;
            let _ = entity.update(cx, |this, cx| this.save_aliases(cx));
        }));
    }

    pub(crate) fn remember_aliases(&mut self, cx: &App) -> Option<BTreeMap<String, String>> {
        let current = &mut self.store.settings.aliases;
        let aliases = self.settings.as_ref()?.read_aliases(current, cx);
        (aliases != *current).then(|| std::mem::replace(current, aliases))
    }

    pub(crate) fn save_aliases(&mut self, cx: &mut Context<Self>) {
        let Some(previous) = self.remember_aliases(cx) else { return };
        if let Err(error) = self.save() {
            self.store.settings.aliases = previous;
            self.report(error, true, cx);
        } else {
            cx.notify();
        }
    }
}

fn directory_label(opener: DirectoryOpener) -> &'static str {
    match opener {
        DirectoryOpener::DirDeck => "DirDeck",
        DirectoryOpener::Explorer => "Explorer",
        DirectoryOpener::System if cfg!(target_os = "macos") => "Finder",
        DirectoryOpener::System if cfg!(windows) => "资源管理器",
        DirectoryOpener::System => "系统默认文件管理器",
    }
}

fn save_buttons(colors: Palette, cx: &mut Context<Launcher>) -> Div {
    div()
        .flex()
        .gap_2()
        .child(colors.button("save-settings", "保存").px_4().bg(colors.chip).on_click(cx.listener(
            |this, _, window, cx| {
                let Some(view) = &this.settings else { return };
                let draft = match view.read_general(&this.store.settings, cx) {
                    Ok(draft) => draft,
                    Err(error) => return this.report(error, true, cx),
                };
                let old = std::mem::replace(&mut this.store.settings, draft);
                if let Err(error) = this.save() {
                    this.store.settings = old;
                    this.report(error, true, cx);
                    return;
                }
                this.toggle_settings(window, cx);
                this.schedule(std::time::Duration::ZERO, window, cx);
                this.report("设置已保存", false, cx);
            },
        )))
        .child(
            colors
                .button("cancel-settings", "取消")
                .px_4()
                .text_color(colors.muted)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_settings(window, cx))),
        )
}

fn render_index(launcher: &Launcher, nas_confirm: bool, colors: Palette, cx: &mut Context<Launcher>) -> Div {
    let actions = [("local", "更新本地索引"), ("nas", "更新 NAS 索引")];
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(div().flex().gap(px(10.)).children(actions.map(|(target, label)| {
            colors
                .button(target, label)
                .px_4()
                .border_1()
                .border_color(colors.accent)
                .text_color(colors.accent)
                .disabled(launcher.updating || nas_confirm)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if target == "nas" {
                        if let Some(view) = &mut this.settings {
                            view.nas_confirm = true;
                        }
                        cx.notify();
                    } else {
                        this.update_index(target, window, cx);
                    }
                }))
        })))
        .when(nas_confirm, |panel| {
            panel.child(
                div().flex().flex_col().gap_2().p_3().rounded_md()
                    .border_1().border_color(colors.accent)
                    .child(format!(
                        "将使用 {} 中的数据库覆盖 ~/.config/fs/ 中的同名文件，并将搜索配置改为 {}。是否继续？",
                        launcher.store.settings.nas_database_dir,
                        launcher.store.settings.fs_search_config,
                    ))
                    .child(div().flex().gap_2()
                        .child(colors.button("nas-confirm", "确认覆盖并更新").on_click(
                            cx.listener(|this, _, window, cx| {
                                let confirmed = this.settings.as_mut().is_some_and(|view| {
                                    std::mem::take(&mut view.nas_confirm)
                                });
                                if confirmed {
                                    this.update_index("nas", window, cx);
                                }
                            }),
                        ))
                        .child(colors.button("nas-cancel", "取消").on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(view) = &mut this.settings {
                                    view.nas_confirm = false;
                                }
                                cx.notify();
                            }),
                        ))),
            )
        })
        .child(colors.hint("NAS 更新使用基础设置中已保存的配置。"))
        .child(colors.hint(launcher.index_status.clone()))
        .child(
            div()
                .id("index-output")
                .h(px(220.))
                .overflow_y_scroll()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(colors.border)
                .text_size(px(12.5))
                .font_weight(FontWeight::NORMAL)
                .children(launcher.index_output.iter().map(|line| div().child(line.clone()))),
        )
}
