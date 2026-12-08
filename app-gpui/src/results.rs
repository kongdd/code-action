use code_action_core::{
    actions::{Action, Mode},
    history::Item,
};
use gpui::{
    AnyElement, Context, FontWeight, HighlightStyle, Hsla, MouseButton, StyledText, div, img,
    prelude::*, px, uniform_list,
};
use gpui_component::menu::{ContextMenuExt as _, PopupMenuItem};
use std::{ops::Range, path::Path};

use crate::{icons::icon_bytes, ui::Palette};
use crate::{
    launcher::{ItemCommand, Launcher},
    shortcuts::PRIMARY,
};

impl Launcher {
    pub(crate) fn render_search(&self, colors: Palette, cx: &mut Context<Self>) -> AnyElement {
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
                .flex()
                .flex_col()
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
        div()
            .flex_1()
            .min_h_0()
            .p_2()
            .child(
                uniform_list(
                    "results",
                    self.items.len(),
                    cx.processor(move |this, range: Range<usize>, _, cx| {
                        range
                            .map(|index| this.result_row(index, &terms, colors, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .size_full()
                .track_scroll(&self.scroll),
            )
            .into_any_element()
    }

    fn result_row(
        &self,
        index: usize,
        terms: &[String],
        colors: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = &self.items[index];
        let pinned = self.store.preferences.favorites.contains(&item.path);
        let title = if pinned { format!("★ {}", item.title) } else { item.title.clone() };
        let shortcut = if index == self.selected {
            "↵".into()
        } else if index < 9 {
            format!("{PRIMARY}{}", index + 1)
        } else {
            String::new()
        };
        let commands = item_menu(self.mode, item, pinned);
        let path = item.path.clone();
        let weak = cx.weak_entity();
        div()
            .id(index)
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(px(52.))
            .gap(px(14.))
            .px_3()
            .rounded_lg()
            .cursor_pointer()
            .hover(|style| style.bg(colors.hover))
            .when(index == self.selected, |el| el.bg(colors.selected))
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
                cx.listener(move |this, _, _, cx| this.select(index, cx)),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.item_command(index, ItemCommand::Open(Action::Default), window, cx);
            }))
            .child(img(item_icon(item)).size(px(34.)).flex_shrink_0())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(highlight(title, terms, colors.accent)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(colors.muted)
                            .child(highlight(item.path.clone(), terms, colors.accent)),
                    ),
            )
            .child(
                div().flex_shrink_0().text_size(px(13.)).text_color(colors.muted).child(shortcut),
            )
            .context_menu(move |mut menu, _, _| {
                for &(label, command) in &commands {
                    let weak = weak.clone();
                    let path = path.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if this.items.get(index).is_some_and(|item| item.path == path) {
                                this.item_command(index, command, window, cx);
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

fn query_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .filter_map(|word| {
            let word = word.to_ascii_lowercase();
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
    let lower = text.to_ascii_lowercase();
    let mut hits: Vec<_> = terms
        .iter()
        .flat_map(|word| lower.match_indices(word).map(move |(pos, _)| pos..pos + word.len()))
        .collect();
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
    fn highlights_overlap_without_splitting_unicode() {
        let terms = query_terms("PATH:论文 *.PDF name:论文.pdf ext:*");
        let text = "Ä论文.PDF";
        let matches: Vec<_> =
            highlight_ranges(text, &terms).into_iter().map(|range| &text[range]).collect();
        assert_eq!(matches, ["论文.PDF"]);
    }
}
