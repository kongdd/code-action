use gpui::{
    Context, Div, FontWeight, Hsla, MouseButton, Render, SharedString, Window, div, img,
    prelude::*, px, rgb,
};
use gpui_component::{
    StyledExt as _,
    Icon,
    button::{Button, ButtonVariants as _},
    input::Input,
    menu::{DropdownMenu as _, PopupMenuItem},
};

use crate::{
    launcher::{Launcher, MODES, mode_name},
    shortcuts::SEARCH_CONTEXT,
};

#[derive(Clone, Copy)]
pub struct Palette {
    pub surface: Hsla,
    pub text: Hsla,
    pub border: Hsla,
    pub muted: Hsla,
    pub selected: Hsla,
    pub hover: Hsla,
    pub chip: Hsla,
    pub accent: Hsla,
}

impl Palette {
    fn new(window: &Window) -> Self {
        use gpui::WindowAppearance::{Dark, VibrantDark};
        let colors = if matches!(window.appearance(), Dark | VibrantDark) {
            [0x1d1f23, 0xe4e7eb, 0x33363c, 0x9298a3, 0x394456, 0x2a2e34, 0x2a2e34, 0x6ea8ff]
        } else {
            [0xffffff, 0x2b2f36, 0xe6e8eb, 0x8b9099, 0xe2eaf8, 0xf5f6f8, 0xeceef1, 0x2f6fd0]
        };
        let [surface, text, border, muted, selected, hover, chip, accent] =
            colors.map(|c| rgb(c).into());
        Self { surface, text, border, muted, selected, hover, chip, accent }
    }

    pub fn button(&self, id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Button {
        Button::new(id).ghost().rounded(px(7.)).label(label)
    }

    fn icon_button(&self, id: &'static str, icon: &'static str) -> Button {
        Button::new(id)
            .ghost()
            .rounded(px(7.))
            .size(px(30.))
            .icon(Icon::default().path(icon).text_color(self.muted))
    }

    pub fn hint(&self, message: impl Into<SharedString>) -> Div {
        div().text_size(px(12.5)).text_color(self.muted).child(message.into())
    }
}

const HEADER_HEIGHT: gpui::Pixels = px(57.);

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = Palette::new(window);
        let body = match &self.settings {
            Some(settings) => settings.render(self, colors, cx).into_any_element(),
            None => self.render_search(window.viewport_size().height - HEADER_HEIGHT, colors, cx),
        };
        div()
            .relative()
            .v_flex()
            .size_full()
            .overflow_hidden()
            .bg(colors.surface)
            .text_color(colors.text)
            .text_size(px(14.))
            .child(self.header(colors, cx))
            .child(body)
            .when_some(self.notice.as_ref(), |el, (message, error)| {
                el.child(
                    div()
                        .absolute()
                        .right_5()
                        .bottom_4()
                        .max_w(px(480.))
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.surface)
                        .shadow_md()
                        .text_size(px(12.))
                        .text_color(if *error { rgb(0xd1453b).into() } else { colors.muted })
                        .child(message.clone()),
                )
            })
    }
}

impl Launcher {
    fn header(&self, colors: Palette, cx: &mut Context<Self>) -> Div {
        let weak = cx.weak_entity();
        let alias = |mode| {
            let (key, fallback) = mode_name(mode);
            self.store
                .settings
                .aliases
                .get(key)
                .filter(|value| !value.is_empty())
                .cloned()
                .unwrap_or_else(|| fallback.into())
        };
        let options = MODES.map(|mode| (mode, alias(mode)));
        let active = self.mode;
        let mode_picker = colors
            .button("mode", format!("{}  ▾", alias(active)))
            .h(px(26.))
            .rounded(px(13.))
            .bg(colors.chip)
            .text_size(px(13.))
            .dropdown_menu(move |mut menu, _, _| {
                for (mode, label) in &options {
                    let mode = *mode;
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(label.clone())
                            .checked(mode_name(mode).0 == mode_name(active).0)
                            .on_click(move |_, window, cx| {
                                let _ =
                                    weak.update(cx, |this, cx| this.change_mode(mode, window, cx));
                            }),
                    );
                }
                menu
            });
        div()
            .h_flex()
            .h(HEADER_HEIGHT)
            .flex_shrink_0()
            .gap_3()
            .px(px(18.))
            .border_b_1()
            .border_color(colors.border)
            .child(
                div()
                    .h_flex()
                    .gap(px(10.))
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .child(img("vscode.svg").size(px(22.)))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Code Action"),
                    ),
            )
            .child(mode_picker)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .key_context(SEARCH_CONTEXT)
                    .on_action(cx.listener(Self::on_search_key))
                    .child(
                        Input::new(&self.query)
                            .appearance(false)
                            .disabled(self.settings.is_some())
                            .text_size(px(17.))
                            .px_0(),
                    ),
            )
            .child(
                colors
                    .icon_button("settings", "icons/settings.svg")
                    .accessibility_label("设置")
                    .tooltip("设置")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_settings(window, cx);
                    })),
            )
            .child(
                colors
                    .icon_button("hide", "icons/close.svg")
                    .accessibility_label("收起或关闭窗口")
                    .tooltip(if crate::desktop::has_tray(cx) {
                        "隐藏窗口"
                    } else {
                        "关闭窗口"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.request_close(window, cx) {
                            window.remove_window();
                        }
                    })),
            )
    }
}

pub(crate) fn form_row(label: impl Into<gpui::SharedString>, input: impl IntoElement) -> Div {
    div()
        .h_flex()
        .gap(px(10.))
        .child(div().w(px(190.)).flex_shrink_0().child(label.into()))
        .child(div().flex_1().min_w_0().child(input))
}
