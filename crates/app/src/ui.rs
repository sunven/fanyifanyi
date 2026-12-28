use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, IconName, Sizable, Theme,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    h_flex,
};

pub const SIDEBAR_WIDTH: Pixels = px(264.);
pub const TWO_PANES: Pixels = px(620.);

pub fn sync_theme(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    let theme = Theme::global_mut(cx);
    let dark = theme.is_dark();
    let ink = |light, night| Hsla::from(rgb(if dark { night } else { light }));
    theme.radius = px(8.);
    theme.shadow = false;
    theme.background = ink(0xffffff, 0x1c1e20);
    theme.foreground = ink(0x1c2528, 0xeff2f2);
    theme.secondary_foreground = ink(0x404d51, 0xc6cecf);
    theme.muted_foreground = ink(0x606c70, 0xa3afb1);
    theme.sidebar = ink(0xf7f8f8, 0x17191b);
    theme.muted = ink(0xebeef0, 0x2c3033);
    theme.border = theme.foreground.opacity(0.1);
    theme.input = theme.foreground.opacity(0.18);
    theme.secondary = theme.muted;
    theme.secondary_hover = ink(0xe0e5e7, 0x383e41);
    theme.secondary_active = ink(0xd4dcde, 0x454c50);
    theme.accent = theme.muted;
    theme.accent_foreground = theme.foreground;
    theme.primary = ink(0x096960, 0x80d9c9);
    theme.primary_hover = ink(0x075951, 0x9ae5d8);
    theme.primary_active = ink(0x064a44, 0x65c3b3);
    theme.primary_foreground = ink(0xffffff, 0x102a27);
    theme.ring = theme.primary;
    theme.caret = theme.primary;
    theme.selection = theme.primary.opacity(0.2);
    theme.danger = ink(0xb7353c, 0xff9999);
    theme.danger_foreground = ink(0xffffff, 0x351011);
    theme.danger_hover = ink(0xa12c32, 0xffadad);
    theme.danger_active = ink(0x91242a, 0xf68787);
}

pub fn segments(cx: &App) -> Div {
    h_flex()
        .flex_shrink_0()
        .p(px(2.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(cx.theme().muted)
}

pub fn segment(id: &'static str, label: &'static str, selected: bool, cx: &App) -> Button {
    let theme = cx.theme();
    let style = ButtonCustomVariant::new(cx).active(theme.secondary_active);
    let style = if selected {
        style
            .color(theme.background)
            .border(theme.border)
            .hover(theme.background)
    } else {
        style.hover(theme.secondary_hover)
    };
    Button::new(id)
        .small()
        .px_3()
        .rounded(px(6.))
        .custom(style)
        .child(
            div()
                .line_height(px(20.))
                .text_color(if selected {
                    theme.primary
                } else {
                    theme.secondary_foreground
                })
                .child(label),
        )
}

pub fn keycap(label: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .flex_shrink_0()
        .justify_center()
        .px_1()
        .h_5()
        .min_w(px(20.))
        .text_xs()
        .line_height(px(16.))
        .rounded(px(4.))
        .border_1()
        .border_color(cx.theme().input)
        .bg(cx.theme().background)
        .text_color(cx.theme().secondary_foreground)
        .child(label.into())
}

pub fn close_button(cx: &App) -> Button {
    Button::new("close")
        .small()
        .compact()
        .ghost()
        .icon(IconName::Close)
        .child(keycap("Esc", cx))
        .tooltip("关闭")
}

/// Use the same line wrapping as the reading surface. Stop once it will scroll.
pub fn wrapped_rows(text: &str, width: Pixels, font_size: Pixels, limit: usize, cx: &App) -> usize {
    let mut wrapper = cx
        .text_system()
        .line_wrapper(font(cx.theme().font_family.clone()), font_size);
    let mut count = 0;
    for line in text.split('\n') {
        if count == limit {
            break;
        }
        count += 1;
        count += wrapper
            .wrap_line(&[LineFragment::text(line)], width.max(px(1.)))
            .take(limit - count)
            .count();
    }
    count
}

pub fn numeric_font(cx: &App) -> Font {
    Font {
        features: FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])),
        ..font(cx.theme().font_family.clone())
    }
}

// GPUI Component 0.5.1 overrides the button foreground on hover. Keep text
// on solid fills legible by setting the foreground on the label itself.
pub fn primary(id: &'static str, label: &'static str, cx: &App) -> Button {
    Button::new(id).primary().child(
        div()
            .line_height(px(20.))
            .text_color(cx.theme().primary_foreground)
            .child(label),
    )
}

pub fn primary_keycap(label: &'static str, cx: &App) -> Div {
    let ink = cx.theme().primary_foreground;
    keycap(label, cx)
        .bg(ink.opacity(0.12))
        .border_color(ink.opacity(0.25))
        .text_color(ink)
}
