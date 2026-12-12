//! Sender avatars: a company logo for companies, a person icon for real people.

use gpui_kit::component::ActiveTheme;
use gpui_kit::*;
use midmail_core::logo::{self, Sender};
use midmail_core::Message;

fn rgb_u32(c: u32) -> Hsla {
    rgb(c).into()
}

/// Is the colour light enough that it needs dark text on top?
fn is_light(c: u32) -> bool {
    let (r, g, b) = (((c >> 16) & 255) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32);
    (0.299 * r + 0.587 * g + 0.114 * b) > 170.0
}

fn person(s: f32, cx: &App) -> AnyElement {
    let th = cx.theme();
    div()
        .size(px(s))
        .flex_none()
        .rounded_full()
        .bg(th.muted_foreground.opacity(0.13))
        .flex()
        .items_center()
        .justify_center()
        .child(svg().path("icons/user-round.svg").size(px(s * 0.56)).text_color(th.muted_foreground.opacity(0.85)))
        .into_any_element()
}

fn badge(s: f32, color: u32, glyph: &str) -> AnyElement {
    let text = if is_light(color) { rgb_u32(0x1b1b1b) } else { rgb_u32(0xffffff) };
    div()
        .size(px(s))
        .flex_none()
        .rounded_lg()
        .bg(rgb_u32(color))
        .flex()
        .items_center()
        .justify_center()
        .text_color(text)
        .font_weight(FontWeight::BOLD)
        .text_size(px(s * if glyph.chars().count() > 1 { 0.34 } else { 0.46 }))
        .child(glyph.to_string())
        .into_any_element()
}

/// Brand with no logo file: just the coloured letter, no tile behind it.
fn flat_glyph(s: f32, color: u32, glyph: &str) -> AnyElement {
    div()
        .size(px(s))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .text_color(rgb_u32(if is_light(color) { 0x1b1b1b } else { color }))
        .font_weight(FontWeight::BOLD)
        .text_size(px(s * 0.7))
        .child(glyph.to_string())
        .into_any_element()
}

fn logo_tile(s: f32, path: std::path::PathBuf) -> AnyElement {
    // just the logo, no tile behind it
    div()
        .size(px(s))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(img(path).size(px(s * 0.72)))
        .into_any_element()
}

/// The avatar for a message's sender at `s` pixels.
pub fn avatar(m: &Message, s: f32, cx: &App) -> AnyElement {
    match logo::classify(&m.from_name, &m.from_addr, m.bulk) {
        Sender::Human => person(s, cx),
        Sender::Brand(b, domain) => match logo::cached(&domain) {
            // near-black logos (X, GitHub, Patreon…) would vanish on dark: draw them in the text colour
            Some(p) if cx.theme().is_dark() && b.color & 0xff_ff_ff < 0x30_30_30 && p.extension().is_some_and(|e| e == "svg") => {
                div().size(px(s)).flex_none().flex().items_center().justify_center().child(svg().external_path(p.to_string_lossy().to_string()).size(px(s * 0.72)).text_color(cx.theme().foreground)).into_any_element()
            }
            Some(p) => logo_tile(s, p),
            None => flat_glyph(s, b.color, b.glyph),
        },
        Sender::Bot(domain) => match logo::cached(&domain) {
            Some(p) => logo_tile(s, p),
            None => {
                let initial = domain.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
                badge(s, 0x6B7280, &initial)
            }
        },
    }
}
