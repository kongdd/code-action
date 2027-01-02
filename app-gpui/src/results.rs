use code_action_core::{
    actions::{Action, Mode},
    history::Item,
};
use gpui::{
    AnyElement, App, Context, FontWeight, HighlightStyle, Hsla, KeyBinding,
    KeyBindingContextPredicate, MouseButton, Pixels, ScrollDelta, ScrollEvent, ScrollStrategy,
    StyledText, TouchPhase, Window, div, img, point, prelude::*, px, uniform_list,
};
use gpui_component::StyledExt as _;
use gpui_component::menu::{ContextMenuExt as _, PopupMenuItem};
use std::{ops::Range, path::Path, rc::Rc};

use crate::{actions::ItemCommand, icons::icon_bytes, launcher::Launcher, ui::Palette};

const PRIMARY: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };
pub const SEARCH_CONTEXT: &str = "CodeActionSearch";
const NUMBER_KEY_COUNT: usize = 10;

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
    let context = format!("{SEARCH_CONTEXT} > Input");
    let predicate = Rc::new(KeyBindingContextPredicate::parse(&context).unwrap());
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
    let context = Some(context.as_str());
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

const ROW_HEIGHT: Pixels = px(52.);
const LIST_PADDING: Pixels = px(8.);

fn viewport_rows(height: Pixels) -> usize {
    ((height - LIST_PADDING * 2.) / ROW_HEIGHT).floor() as usize
}

fn whole_scroll_rows(delta: ScrollDelta, remainder: &mut Pixels) -> isize {
    match delta {
        ScrollDelta::Pixels(delta) => {
            *remainder += delta.y;
            let rows = (*remainder / ROW_HEIGHT) as isize;
            *remainder -= ROW_HEIGHT * rows as f32;
            rows
        }
        ScrollDelta::Lines(delta) if delta.y != 0. => {
            *remainder = Pixels::ZERO;
            (delta.y.abs().round().max(1.) * delta.y.signum()) as isize
        }
        ScrollDelta::Lines(_) => 0,
    }
}

fn visible_shortcut_rows(top: Pixels, height: Pixels, count: usize) -> Range<usize> {
    let end = (((top + height) / ROW_HEIGHT).floor() as usize).min(count);
    let start = ((top / ROW_HEIGHT).ceil() as usize).min(end);
    start..end.min(start + NUMBER_KEY_COUNT)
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
            SearchKey::Open => self.item_command(self.selected, open, cx),
            SearchKey::OpenRow(slot) => {
                if let Some(index) = self.shortcut_rows().nth(slot) {
                    self.item_command(index, open, cx);
                }
            }
            SearchKey::Pin => self.item_command(self.selected, ItemCommand::Pin, cx),
            SearchKey::Minimize => self.minimize(window, cx),
        }
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let index = index.min(self.items.len().saturating_sub(1));
        if self.selected != index {
            self.selected = index;
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn shortcut_rows(&self) -> Range<usize> {
        let scroll = self.scroll.0.borrow();
        let Some(size) = scroll.last_item_size else { return 0..0 };
        visible_shortcut_rows(-scroll.base_handle.offset().y, size.item.height, self.items.len())
    }

    fn scroll_results(&mut self, event: &ScrollEvent, visible: usize, cx: &mut Context<Self>) {
        if event.touch_phase == TouchPhase::Started {
            self.scroll_remainder = Pixels::ZERO;
        }
        let rows = whole_scroll_rows(event.delta, &mut self.scroll_remainder);
        if rows == 0 {
            return;
        }

        let scroll = &self.scroll.0.borrow().base_handle;
        let top = (-scroll.offset().y / ROW_HEIGHT).round() as usize;
        let last = self.items.len().saturating_sub(visible);
        let next = top.saturating_add_signed(-rows).min(last);
        if next == 0 || next == last {
            self.scroll_remainder = Pixels::ZERO;
        }
        if next != top {
            scroll.set_offset(point(Pixels::ZERO, -(ROW_HEIGHT * next)));
            cx.notify();
        }
    }

    pub(crate) fn render_search(
        &self,
        height: Pixels,
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.loading {
            return colors.hint("搜索中…").px_5().py_3().into_any_element();
        }
        let query = self.query.read(cx).value();
        if self.items.is_empty() {
            let message = if matches!(self.mode, Mode::Fs) && query.trim().is_empty() {
                "输入关键词搜索全部文件索引"
            } else {
                "没有匹配结果"
            };
            return div()
                .flex_1()
                .v_flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .pb_12()
                .text_color(colors.muted)
                .child(img("file.svg").size(px(40.)).opacity(0.35))
                .child(message)
                .child(colors.hint(format!("↑↓ 选择 · ↵ 打开 · {PRIMARY}↵ 置顶 · Esc 隐藏")))
                .into_any_element();
        }
        let terms = if matches!(self.mode, Mode::Fs) { query_terms(&query) } else { Vec::new() };
        let visible = viewport_rows(height);
        div()
            .flex_1()
            .min_h_0()
            .p(LIST_PADDING)
            .child(
                uniform_list(
                    "results",
                    self.items.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        let shortcuts = this.shortcut_rows();
                        range
                            .map(|index| {
                                let number =
                                    shortcuts.contains(&index).then(|| index - shortcuts.start);
                                this.result_row(index, number, &terms, colors, cx)
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .h(ROW_HEIGHT * visible)
                // Replace pixel scrolling with whole-row steps, keeping list virtualization.
                .overflow_hidden()
                .track_scroll(&self.scroll)
                .on_scroll(cx.listener(move |this, event, _, cx| {
                    this.scroll_results(event, visible, cx);
                })),
            )
            .into_any_element()
    }

    fn result_row(
        &self,
        index: usize,
        number: Option<usize>,
        terms: &[String],
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = &self.items[index];
        let pinned = self.store.preferences.favorites.contains(&item.path);
        let title = display_path(&item.title, item.remote);
        let title = if pinned { format!("★ {title}") } else { title };
        let commands = item_menu(self.mode, item, pinned);
        let path = item.path.clone();
        let weak = cx.weak_entity();
        div()
            .id(index)
            .relative()
            .h_flex()
            .w_full()
            .h(ROW_HEIGHT)
            .gap(px(14.))
            .px_3()
            .rounded_lg()
            .cursor_pointer()
            .when_else(
                index == self.selected,
                |row| row.bg(colors.selected),
                |row| row.hover(|style| style.bg(colors.hover)),
            )
            .when(self.cut_path.as_deref() == Some(item.path.as_str()), |row| {
                row.child(
                    div()
                        .absolute()
                        .left(px(3.))
                        .top(px(14.))
                        .w(px(3.))
                        .h(px(24.))
                        .rounded(px(2.))
                        .bg(gpui::rgb(0xd96b68)),
                )
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    this.pointer_position = Some(event.position);
                    this.select(index, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                // Only a real pointer movement selects a row; never scroll from hover.
                // A stationary cursor after keyboard scrolling or menu dismissal must not reselect.
                if this.pointer_position.replace(event.position) != Some(event.position)
                    && event.pressed_button.is_none()
                    && index < this.items.len()
                    && this.selected != index
                {
                    this.selected = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.item_command(index, ItemCommand::Open(Action::Default), cx);
            }))
            .child(img(item_icon(item)).size(px(34.)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(highlight(title, terms, colors.accent)),
                    )
                    .child(div().truncate().text_size(px(12.5)).text_color(colors.muted).child(
                        highlight(display_path(&item.path, item.remote), terms, colors.accent),
                    )),
            )
            .when_some(number, |row, number| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.))
                        .text_color(colors.muted)
                        .child(format!("{PRIMARY}{number}")),
                )
            })
            .context_menu(move |mut menu, _, _| {
                for &(label, command) in &commands {
                    let weak = weak.clone();
                    let path = path.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.pointer_position = Some(window.mouse_position());
                            if this.items.get(index).is_some_and(|item| item.path == path) {
                                this.item_command(index, command, cx);
                            }
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }
}

fn item_menu(mode: Mode, item: &Item, pinned: bool) -> Vec<(&'static str, ItemCommand)> {
    use ItemCommand::*;
    let mut items = Vec::new();
    if !item.remote {
        items.push(("用默认软件打开", Open(Action::System)));
    }
    if !item.path.starts_with("ssh://") {
        items.push(("用 VSCode 打开", Open(Action::Vscode)));
    }
    if !item.remote
        || item.path.starts_with("ssh://")
        || item.path.starts_with("vscode-remote://ssh-remote+")
    {
        items.push(("用 Zed 打开", Open(Action::Zed)));
    }
    if !item.remote {
        items.extend([
            ("打开所在目录", Open(Action::Directory)),
            ("在终端打开", Open(Action::Terminal)),
        ]);
    }
    items.push((if pinned { "取消置顶" } else { "置顶" }, Pin));
    if !item.remote {
        items.push(("复制文件", CopyFile));
        #[cfg(target_os = "macos")]
        items.push(("剪切文件", CutFile));
    }
    items.extend([("复制路径", CopyPath), ("复制 Linux 路径", CopyLinuxPath)]);
    if !matches!(mode, Mode::Fs) && item.vscode_history {
        items.push(("从 VSCode 历史记录移除", RemoveHistory));
    }
    items
}

fn item_icon(item: &Item) -> String {
    if item.remote {
        return "remote.svg".into();
    }
    let name = item.path.rsplit(['/', '\\']).next().unwrap_or_default();
    let Some(ext) = Path::new(name).extension().and_then(|ext| ext.to_str()) else {
        return "folder.svg".into();
    };
    let icon = format!("{}.svg", ext.to_ascii_lowercase());
    if icon_bytes(&icon).is_some() { icon } else { "file.svg".into() }
}

// Match decodeURIComponent's fallback for malformed escapes or invalid UTF-8.
fn display_path(path: &str, remote: bool) -> String {
    if !remote {
        return path.to_owned();
    }
    let bytes = path.as_bytes();
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'%'
            && !bytes.get(i + 1..i + 3).is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        {
            return path.to_owned();
        }
    }
    percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| path.to_owned())
}

fn query_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .filter_map(|word| {
            let word = word.to_lowercase();
            let term = match word.split_once(':') {
                Some(("path" | "name" | "ext", value)) => value,
                _ => &word,
            }
            .replace('*', "");
            (term.chars().nth(1).is_some()).then_some(term)
        })
        .collect()
}

fn highlight_ranges(text: &str, terms: &[String]) -> Vec<Range<usize>> {
    // Lowercase Unicode may expand a character (e.g. İ); retain a mapping
    // from folded UTF-8 bytes to original character boundaries for StyledText.
    let mut lower = String::new();
    let mut origin = Vec::new();
    for (start, ch) in text.char_indices() {
        let folded: String = ch.to_lowercase().collect();
        origin.extend(std::iter::repeat_n(start..start + ch.len_utf8(), folded.len()));
        lower.push_str(&folded);
    }
    let mut hits = Vec::new();
    for term in terms {
        if term.is_empty() {
            continue;
        }
        for (pos, matched) in lower.match_indices(term) {
            let end = pos + matched.len() - 1;
            hits.push(origin[pos].start..origin[end].end);
        }
    }
    hits.sort_unstable_by_key(|hit| hit.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for hit in hits {
        if let Some(last) = merged.last_mut().filter(|last| hit.start <= last.end) {
            last.end = last.end.max(hit.end);
        } else {
            merged.push(hit);
        }
    }
    merged
}

fn highlight(text: String, terms: &[String], color: Hsla) -> StyledText {
    let style = HighlightStyle {
        color: Some(color),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let hits = highlight_ranges(&text, terms);
    StyledText::new(text).with_highlights(hits.into_iter().map(|range| (range, style)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_fits_only_whole_rows() {
        assert_eq!(viewport_rows(px(563.)), 10);
        assert_eq!(viewport_rows(px(536.)), 10);
        assert_eq!(viewport_rows(px(535.)), 9);
        assert_eq!(viewport_rows(px(10.)), 0);
    }

    #[test]
    fn trackpad_accumulates_and_wheel_steps_whole_rows() {
        let mut remainder = Pixels::ZERO;
        let trackpad = |y| ScrollDelta::Pixels(point(px(0.), px(y)));
        assert_eq!(whole_scroll_rows(trackpad(-25.), &mut remainder), 0);
        assert_eq!(whole_scroll_rows(trackpad(-28.), &mut remainder), -1);
        assert_eq!(remainder, px(-1.));
        assert_eq!(whole_scroll_rows(trackpad(106.), &mut remainder), 2);
        assert_eq!(remainder, px(1.));

        let wheel = ScrollDelta::Lines(point(0., -0.25));
        assert_eq!(whole_scroll_rows(wheel, &mut remainder), -1);
        assert_eq!(remainder, Pixels::ZERO);
    }

    #[test]
    fn number_shortcuts_follow_fully_visible_rows() {
        assert_eq!(visible_shortcut_rows(px(0.), px(580.), 40), 0..10);
        assert_eq!(visible_shortcut_rows(px(520.), px(580.), 40), 10..20);
        assert_eq!(visible_shortcut_rows(px(530.), px(250.), 40), 11..15);
        assert_eq!(visible_shortcut_rows(px(530.), px(250.), 13), 11..13);
        assert!(visible_shortcut_rows(px(0.), px(580.), 0).is_empty());
    }

    #[test]
    fn menus_keep_local_and_remote_actions_distinct() {
        let local = Item::new("/tmp/project".into());
        let remote = Item::new("ssh://host/project".into());
        let labels = |item: &Item| {
            item_menu(Mode::Vscode, item, false)
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>()
        };
        assert!(labels(&local).contains(&"复制文件"));
        assert_eq!(&labels(&local)[..3], &["用默认软件打开", "用 VSCode 打开", "用 Zed 打开"]);
        assert!(!labels(&remote).contains(&"用默认软件打开"));
        assert!(labels(&remote).contains(&"用 Zed 打开"));
        assert!(!labels(&remote).contains(&"复制文件"));
        assert!(!labels(&remote).contains(&"用 VSCode 打开"));
        assert!(!labels(&remote).contains(&"打开所在目录"));
    }

    #[test]
    fn history_removal_only_for_vscode_project_results() {
        let mut item = Item::new("/tmp/project".into());
        item.vscode_history = true;
        let has_remove = |mode| {
            item_menu(mode, &item, true)
                .iter()
                .any(|(_, cmd)| matches!(cmd, ItemCommand::RemoveHistory))
        };
        assert!(has_remove(Mode::Vscode));
        assert!(!has_remove(Mode::Fs));
        assert!(item_menu(Mode::Vscode, &item, true).iter().any(|(label, _)| *label == "取消置顶"));
    }

    #[test]
    fn remote_paths_decode_for_display_only() {
        assert_eq!(
            display_path("ssh://host/a%20b/%E8%AE%BA%E6%96%87", true),
            "ssh://host/a b/论文"
        );
        assert_eq!(display_path("ssh://host/%FF", true), "ssh://host/%FF");
        assert_eq!(display_path("ssh://host/a%20b%Z", true), "ssh://host/a%20b%Z");
        assert_eq!(display_path("/tmp/a%20b", false), "/tmp/a%20b");
    }

    #[test]
    fn unicode_case_highlights_keep_original_boundaries() {
        let text = "ÄPFEL İSTANBUL ÉCOLE";
        let terms = query_terms("äpfel i̇stanbul école");
        let hits: Vec<_> =
            highlight_ranges(text, &terms).into_iter().map(|range| &text[range]).collect();
        assert_eq!(hits, ["ÄPFEL", "İSTANBUL", "ÉCOLE"]);
    }

    #[test]
    fn highlights_overlap_without_splitting_unicode() {
        let terms = query_terms("PATH:论文 *.PDF name:论文.pdf ext:*");
        let text = "Ä论文.PDF";
        let matches: Vec<_> =
            highlight_ranges(text, &terms).into_iter().map(|range| &text[range]).collect();
        assert_eq!(matches, ["论文.PDF"]);
    }
}
