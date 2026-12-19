//! Main window. One calm column: tabs (Important · Other · Snoozed) → list → reader opens over it.
//! Everything else (accounts, refresh, config) lives behind a single "⋯" menu.

use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::Icon;
use midmail_core::extras::{self, UnsubPlan};
use midmail_core::prefs::{AlertStyle, ThemePref};
use midmail_core::{labels, otp, Draft, Message, Provider, ReplyTo, View};

use std::time::Duration;

use crate::avatar;
use crate::intro;
use crate::smooth::Smooth;
use crate::store::SortBy;
use crate::store::Store;
use crate::util;

/// no centred column any more: the list uses the whole window
const ACCT_W: f32 = 170.;
/// width / height of the midmail wordmark
const WORDMARK_RATIO: f32 = 2.73;
const DATE_W: f32 = 84.;
const COLUMN_W: f32 = 100_000.0;

/// Apple-style motion: quick start, long soft landing.
fn glide(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint())
}

/// Lucide icon for Buttons (`.icon(ic("pin"))`).
fn ic(name: &str) -> Icon {
    Icon::empty().path(format!("icons/{name}.svg"))
}

/// Free-standing tinted icon.
fn glyph(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// Hover text for things that aren't obvious. `.tooltip(tip("..."))` on any id'd element.
fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| Tooltip::new(text).build(window, cx)
}

/// Short form of a link for display: "site.com/path…" on one line.
fn short_url(u: &str) -> String {
    let s = u.trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("www.");
    let s = s.split(['?', '#']).next().unwrap_or(s).trim_end_matches('/');
    if s.chars().count() > 42 {
        format!("{}…", s.chars().take(40).collect::<String>())
    } else {
        s.to_string()
    }
}

/// Email body with clickable links, each shortened so a tracking URL doesn't eat five lines.
/// Right-click on a link: (url, where) → show the link menu.
type LinkMenu = std::rc::Rc<dyn Fn(String, Point<Pixels>, &mut Window, &mut App)>;

/// Open a link in the default browser (via the shell, never Explorer).
fn open_link(u: &str, cx: &mut App) {
    let u = u.trim();
    let has_scheme = u.split_once(':').is_some_and(|(s, _)| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)));
    if has_scheme {
        cx.open_url(u);
    } else {
        cx.open_url(&format!("https://{u}"));
    }
}

fn linkify(id: impl Into<ElementId>, body: &str, on_menu: LinkMenu) -> AnyElement {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r#"https?://[^\s<>"'\])]+"#).unwrap());
    let mut text = String::new();
    let mut ranges = vec![];
    let mut urls = vec![];
    // 1) links from HTML ("go here" -> url) arrive as marked spans
    let mut bare = String::new();
    let mut marked: Vec<(std::ops::Range<usize>, String)> = vec![];
    let mut rest = body;
    while let Some(a) = rest.find(midmail_core::html::LINK_OPEN) {
        bare.push_str(&rest[..a]);
        let after = &rest[a + midmail_core::html::LINK_OPEN.len_utf8()..];
        let (Some(m), Some(c)) = (after.find(midmail_core::html::LINK_MID), after.find(midmail_core::html::LINK_CLOSE)) else {
            rest = after;
            continue;
        };
        if m > c {
            rest = after;
            continue;
        }
        let label = &after[..m];
        let url = &after[m + midmail_core::html::LINK_MID.len_utf8()..c];
        let start = bare.len();
        // a label that is itself a URL gets shortened like a bare link
        let shown = if label.starts_with("http") { short_url(label) } else { label.to_string() };
        bare.push_str(&shown);
        marked.push((start..bare.len(), url.to_string()));
        rest = &after[c + midmail_core::html::LINK_CLOSE.len_utf8()..];
    }
    bare.push_str(rest);
    // 2) bare URLs typed in plain-text mail
    let mut last = 0;
    let mut mi = 0;
    for m in re.find_iter(&bare) {
        if marked.iter().any(|(r, _)| r.start < m.end() && m.start() < r.end) {
            continue;
        }
        while mi < marked.len() && marked[mi].0.start < m.start() {
            let (r, u) = &marked[mi];
            text.push_str(&bare[last..r.start]);
            let s0 = text.len();
            text.push_str(&bare[r.clone()]);
            ranges.push(s0..text.len());
            urls.push(u.clone());
            last = r.end;
            mi += 1;
        }
        let url = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']);
        text.push_str(&bare[last..m.start()]);
        let start = text.len();
        text.push_str(&short_url(url));
        ranges.push(start..text.len());
        urls.push(url.to_string());
        last = m.start() + url.len();
    }
    while mi < marked.len() {
        let (r, u) = &marked[mi];
        text.push_str(&bare[last..r.start]);
        let s0 = text.len();
        text.push_str(&bare[r.clone()]);
        ranges.push(s0..text.len());
        urls.push(u.clone());
        last = r.end;
        mi += 1;
    }
    text.push_str(&bare[last..]);
    let link = HighlightStyle {
        color: Some(hsla(0.903, 0.85, 0.6, 1.)),
        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(hsla(0.903, 0.85, 0.6, 0.5)), wavy: false }),
        ..Default::default()
    };
    // bold markers: drop them, remap link ranges, and remember the bold spans
    use midmail_core::html::{BOLD_CLOSE, BOLD_OPEN};
    let mut map = vec![0usize; text.len() + 1];
    let mut clean = String::with_capacity(text.len());
    let mut bolds = vec![];
    let mut bold_from: Option<usize> = None;
    for (i, c) in text.char_indices() {
        map[i] = clean.len();
        match c {
            BOLD_OPEN => bold_from = Some(clean.len()),
            BOLD_CLOSE => {
                if let Some(f) = bold_from.take() {
                    if clean.len() > f {
                        bolds.push(f..clean.len());
                    }
                }
            }
            _ => clean.push(c),
        }
    }
    map[text.len()] = clean.len();
    if let Some(f) = bold_from {
        bolds.push(f..clean.len());
    }
    let ranges: Vec<_> = ranges.iter().map(|r| map[r.start]..map[r.end]).collect();
    let text = clean;
    let strong = HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = bolds.into_iter().map(|r| (r, strong)).collect();
    // links win where they overlap bold
    highlights.retain(|(b, _)| !ranges.iter().any(|l| l.start < b.end && b.start < l.end));
    highlights.extend(ranges.iter().map(|r| (r.clone(), link)));
    highlights.sort_by_key(|(r, _)| r.start);
    // which link the pointer is on, and whether this press was a right-click (menu, not open)
    let hovered: std::rc::Rc<std::cell::Cell<Option<usize>>> = Default::default();
    let right: std::rc::Rc<std::cell::Cell<bool>> = Default::default();
    let urls = std::rc::Rc::new(urls);
    let link_ranges = ranges.clone();
    let (h1, r1, r2, u1, u2) = (hovered.clone(), right.clone(), right.clone(), urls.clone(), urls.clone());
    let text_el = InteractiveText::new(id, StyledText::new(text).with_highlights(highlights))
        .on_hover(move |ix, _, _, _| {
            h1.set(ix.and_then(|c| link_ranges.iter().position(|r| r.contains(&c))));
        })
        .on_click(ranges, move |ix, _, cx| {
            if r1.get() {
                return;
            }
            if let Some(u) = u1.get(ix) {
                open_link(u, cx);
            }
        });
    div()
        .on_mouse_down(MouseButton::Left, move |_, _, _| r2.set(false))
        .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
            right.set(true);
            if let Some(u) = hovered.get().and_then(|i| u2.get(i)) {
                on_menu(u.clone(), ev.position, window, cx);
                cx.stop_propagation();
            }
        })
        .child(text_el)
        .into_any_element()
}

/// Email body with its shape: headings bigger, paragraphs spaced, bold and links kept.
fn rich_body(body: &str, on_menu: LinkMenu) -> AnyElement {
    use midmail_core::html::{FORMATTED, HEAD};
    enum Block {
        Head(u8, String),
        Para(String),
    }
    let mut blocks: Vec<Block> = vec![];
    let mut para = String::new();
    let flush = |para: &mut String, blocks: &mut Vec<Block>| {
        let t = para.trim_end().to_string();
        if !t.trim().is_empty() {
            blocks.push(Block::Para(t));
        }
        para.clear();
    };
    for line in body.trim_start_matches(FORMATTED).lines() {
        if let Some(rest) = line.strip_prefix(HEAD) {
            let mut ch = rest.chars();
            let level = ch.next().and_then(|c| c.to_digit(10)).unwrap_or(2) as u8;
            let text = ch.as_str().trim().to_string();
            flush(&mut para, &mut blocks);
            // a "heading" that is really a paragraph in a big font
            if text.chars().count() > 140 {
                blocks.push(Block::Para(text));
            } else if !text.is_empty() {
                blocks.push(Block::Head(level, text));
            }
        } else if line.trim().is_empty() {
            flush(&mut para, &mut blocks);
        } else {
            if !para.is_empty() {
                para.push('\n');
            }
            para.push_str(line);
        }
    }
    flush(&mut para, &mut blocks);
    div()
        .flex()
        .flex_col()
        .gap_3()
        .children(blocks.into_iter().enumerate().map(|(i, b)| match b {
            Block::Head(l, t) => div()
                .pt(px(if i == 0 { 0. } else { 6. }))
                .font_weight(if l == 1 { FontWeight::BOLD } else { FontWeight::SEMIBOLD })
                .line_height(relative(1.25))
                .map(|d| match l {
                    1 => d.text_2xl(),
                    2 => d.text_xl(),
                    _ => d.text_lg(),
                })
                .child(linkify(("body-h", i), &t, on_menu.clone()))
                .into_any_element(),
            Block::Para(t) => div().text_sm().line_height(relative(1.65)).child(linkify(("body-p", i), &t, on_menu.clone())).into_any_element(),
        }))
        .into_any_element()
}

/// What a dragged row carries.
#[derive(Clone)]
struct DragRow(Message);

/// The little chip that follows the cursor while dragging.
struct Ghost(String);
impl Render for Ghost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(300.))
            .truncate()
            .px_3()
            .py_2()
            .rounded_lg()
            .bg(hsla(0.72, 0.8, 0.62, 0.95))
            .text_color(white())
            .text_sm()
            .shadow_lg()
            .child(self.0.clone())
    }
}

#[derive(Clone, Copy)]
enum ToastAct {
    Undo(u64),
}

struct SettingsState {
    g_id: Entity<InputState>,
    g_secret: Entity<InputState>,
    m_id: Entity<InputState>,
    poll_a: Entity<InputState>,
    poll_i: Entity<InputState>,
    ai_key: Entity<InputState>,
    ai_model: Entity<InputState>,
    notifications: bool,
}

struct Compose {
    /// days to wait for a reply before nagging (None = off)
    remind_days: Option<i64>,
    later_open: bool,
    account_id: String,
    to: Entity<InputState>,
    subject: Entity<InputState>,
    body: Entity<TextareaState>,
    reply_to: Option<ReplyTo>,
}

pub struct MailView {
    store: Entity<Store>,
    search: Entity<InputState>,
    compose: Option<Compose>,
    /// settings: glass see-through amount and custom tint hue
    clear_slider: Entity<SliderState>,
    hue_slider: Entity<SliderState>,
    reading: bool,
    menu_open: bool,
    snooze_for: Option<Message>,
    toast: Option<String>,
    toast_act: Option<ToastAct>,
    summary: Option<(String, String)>,
    ai_busy: bool,
    sig_edit: Option<(String, Entity<TextareaState>)>,
    settings: Option<SettingsState>,
    /// right-click menu: which mail, where
    ctx_menu: Option<(Message, Point<Pixels>)>,
    /// right-clicked link in the reader: (url, where)
    link_menu: Option<(String, Point<Pixels>)>,
    /// big attachment preview: (name, file, preview image)
    lightbox: Option<(String, String, Option<std::path::PathBuf>)>,
    thumbs_asked: std::collections::HashSet<String>,
    glass_applied: Option<bool>,
    list_scroll: UniformListScrollHandle,
    list_smooth: Smooth,
    reader_smooth: Smooth,
    settings_smooth: Smooth,
    splash: Option<u64>,
    splash_n: u64,
    seen_account_seq: u64,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
    _ticker: Task<()>,
}

impl MailView {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let mut subs = vec![];
subs.push(cx.observe(&store, |this, store, cx| {
            let seq = store.read(cx).account_seq;
            if seq != this.seen_account_seq {
                this.seen_account_seq = seq;
                this.start_splash(cx);
            }
            cx.notify();
        }));
        subs.push(cx.subscribe_in(&search, window, |this, state, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Change) {
                let q = state.read(cx).value().to_string();
                this.store.update(cx, |s, cx| s.set_query(q, cx));
            }
        }));
        // fast polling only while a midmail window is focused; instant refresh on focus
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            let engine = this.store.read(cx).engine.clone();
            engine.set_active(active);
            if active {
                engine.refresh();
            }
        }));
        // snoozes expire and counts tick even when nothing syncs
        let ticker = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
            if this.update(cx, |this, cx| this.store.update(cx, |s, cx| s.reload(cx))).is_err() {
                break;
            }
        });
        // undo-send / scheduled mail / "no reply" nudges
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            if this
                .update(cx, |this, cx| {
                    this.store.update(cx, |s, cx| s.pump(cx));
                    let msg = this.store.update(cx, |s, _| s.reminder_msgs.pop());
                    if let Some(m) = msg {
                        this.toast_for(m, None, 6000, cx);
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        store.update(cx, |s, cx| s.reload(cx)); // also kicks off logo downloads
        let had_accounts = !store.read(cx).accounts.is_empty();
        let list_scroll = UniformListScrollHandle::new();
        let p0 = store.read(cx).prefs;
        let clear_slider = cx.new(|_| SliderState::new().min(0.).max(100.).step(1.).default_value((p0.glass_clear * 100.).round()));
        let hue_slider = cx.new(|_| SliderState::new().min(0.).max(360.).step(1.).default_value((p0.glass_tint.unwrap_or(0.83) * 360.).round()));
        subs.push(cx.subscribe_in(&clear_slider, window, |this, _, ev: &SliderEvent, _, cx| {
            if let SliderEvent::Change(v) = ev {
                let v = (v.start() / 100.).clamp(0., 1.);
                this.store.update(cx, |s, cx| s.set_prefs(|p| p.glass_clear = v, cx));
            }
        }));
        subs.push(cx.subscribe_in(&hue_slider, window, |this, _, ev: &SliderEvent, _, cx| {
            if let SliderEvent::Change(v) = ev {
                let h = (v.start() / 360.).clamp(0., 1.);
                this.store.update(cx, |s, cx| s.set_prefs(|p| p.glass_tint = Some(h), cx));
            }
        }));
        let mut this = Self {
            store,
            search,
            compose: None,
            clear_slider,
            hue_slider,
            reading: false,
            menu_open: false,
            snooze_for: None,
            toast: None,
            toast_act: None,
            summary: None,
            ai_busy: false,
            sig_edit: None,
            settings: None,
            ctx_menu: None,
            link_menu: None,
            lightbox: None,
            thumbs_asked: Default::default(),
            glass_applied: None,
            list_scroll: list_scroll.clone(),
            list_smooth: Smooth::new(list_scroll.0.borrow().base_handle.clone()),
            reader_smooth: Smooth::new(ScrollHandle::new()),
            settings_smooth: Smooth::new(ScrollHandle::new()),
            splash: None,
            splash_n: 0,
            seen_account_seq: 0,
            focus: cx.focus_handle(),
            _subs: subs,
            _ticker: ticker,
        };
        this.seen_account_seq = this.store.read(cx).account_seq;
        if had_accounts {
            this.start_splash(cx);
        }
        if std::env::var("MIDMAIL_OPEN").as_deref() == Ok("settings") {
            this.open_settings(window, cx);
        }
        this
    }

    fn start_splash(&mut self, cx: &mut Context<Self>) {
        self.splash_n += 1;
        let n = self.splash_n;
        self.splash = Some(n);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(3000)).await;
            let _ = this.update(cx, |this, cx| {
                if this.splash == Some(n) {
                    this.splash = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn select_message(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.compose = None;
        self.menu_open = false;
        self.reading = true;
        self.reader_smooth.reset();
        let id = id.to_string();
        self.store.update(cx, |s, cx| s.select(&id, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn close_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Esc peels one layer at a time: modal → menu → compose → reader
        if self.lightbox.is_some() {
            self.lightbox = None;
        } else if self.ctx_menu.is_some() {
            self.ctx_menu = None;
        } else if self.splash.is_some() || self.store.read(cx).connecting {
            self.splash = None;
            self.store.update(cx, |s, _| s.connecting = false);
        } else if self.sig_edit.is_some() {
            self.sig_edit = None;
        } else if self.settings.is_some() {
            self.apply_settings(cx);
            self.settings = None;
        } else if self.snooze_for.is_some() {
            self.snooze_for = None;
        } else if self.menu_open {
            self.menu_open = false;
        } else if self.compose.is_some() {
            self.compose = None;
        } else if self.reading {
            self.reading = false;
            self.store.update(cx, |s, _| s.selected = None);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn open_compose(&mut self, reply: Option<Message>, window: &mut Window, cx: &mut Context<Self>) {
        let (account_id, provider) = {
            let st = self.store.read(cx);
            let id = reply
                .as_ref()
                .map(|m| m.account_id.clone())
                .or_else(|| st.filter.account.clone())
                .or_else(|| st.accounts.first().map(|a| a.id.clone()))
                .unwrap_or_default();
            let p = st.accounts.iter().find(|a| a.id == id).map(|a| a.provider);
            (id, p)
        };
        if account_id.is_empty() {
            return;
        }
        self.menu_open = false;
        let to = cx.new(|cx| InputState::new(window, cx).placeholder("To"));
        let subject = cx.new(|cx| InputState::new(window, cx).placeholder("Subject"));
        let body = cx.new(|cx| TextareaState::new(window, cx));
        let sig = midmail_core::signatures::block(&self.store.read(cx).signature(&account_id));
        let mut reply_to = None;
        if !sig.is_empty() {
            body.update(cx, |s, cx| s.set_value(sig.clone(), window, cx));
        }
        if let Some(m) = &reply {
            to.update(cx, |s, cx| s.set_value(m.from_addr.clone(), window, cx));
            subject.update(cx, |s, cx| s.set_value(util::re_subject(&m.subject), window, cx));
            // Gmail doesn't add the quoted original for us; Outlook's reply endpoint does.
            if provider == Some(Provider::Gmail) {
                let q = format!("{sig}\n\n{}", util::quote(&midmail_core::html::plain(&m.body), m.sender_display(), m.date));
                body.update(cx, |s, cx| s.set_value(q, window, cx));
            }
            reply_to = Some(ReplyTo {
                remote_id: m.remote_id.clone(),
                thread_id: m.thread_id.clone(),
                message_id_hdr: m.message_id_hdr.clone(),
            });
        }
        self.compose = Some(Compose { account_id, to, subject, body, reply_to, remind_days: None, later_open: false });
        cx.notify();
    }

    /// Reopen a draft (Undo send, or editing a scheduled mail).
    fn reopen_draft(&mut self, d: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let to = cx.new(|cx| InputState::new(window, cx).placeholder("To"));
        let subject = cx.new(|cx| InputState::new(window, cx).placeholder("Subject"));
        let body = cx.new(|cx| TextareaState::new(window, cx));
        to.update(cx, |s, cx| s.set_value(d.to.clone(), window, cx));
        subject.update(cx, |s, cx| s.set_value(d.subject.clone(), window, cx));
        body.update(cx, |s, cx| s.set_value(d.body.clone(), window, cx));
        self.reading = false;
        self.compose = Some(Compose { account_id: d.account_id, to, subject, body, reply_to: d.reply_to, remind_days: None, later_open: false });
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let c = self.store.read(cx).engine.config();
        let mk = |ph: &'static str, v: String, window: &mut Window, cx: &mut Context<Self>| {
            let st = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
            st.update(cx, |s, cx| s.set_value(v, window, cx));
            st
        };
        let g_id = mk("Google client ID", c.google.client_id.clone(), window, cx);
        let g_secret = mk("Google client secret", c.google.client_secret.clone(), window, cx);
        let m_id = mk("Microsoft application (client) ID", c.microsoft.client_id.clone(), window, cx);
        let poll_a = mk("5", c.poll_active_secs.to_string(), window, cx);
        let poll_i = mk("20", c.poll_idle_secs.to_string(), window, cx);
        let ai_key = mk("sk-ant-…", c.anthropic_api_key.clone(), window, cx);
        let ai_model = mk("claude-haiku-5-5", c.ai_model.clone(), window, cx);
        self.menu_open = false;
        self.compose = None;
        self.reading = false;
        self.settings = Some(SettingsState { g_id, g_secret, m_id, poll_a, poll_i, ai_key, ai_model, notifications: c.notifications });
        cx.notify();
    }

    /// Write the Settings fields into the live config (no restart needed).
    fn apply_settings(&mut self, cx: &mut Context<Self>) {
        let Some(st) = &self.settings else { return };
        let engine = self.store.read(cx).engine.clone();
        let mut c = engine.config();
        c.google.client_id = st.g_id.read(cx).value().trim().to_string();
        c.google.client_secret = st.g_secret.read(cx).value().trim().to_string();
        c.microsoft.client_id = st.m_id.read(cx).value().trim().to_string();
        c.poll_active_secs = st.poll_a.read(cx).value().trim().parse::<u64>().unwrap_or(5).clamp(2, 600);
        c.poll_idle_secs = st.poll_i.read(cx).value().trim().parse::<u64>().unwrap_or(20).clamp(5, 3600);
        c.anthropic_api_key = st.ai_key.read(cx).value().trim().to_string();
        c.ai_model = st.ai_model.read(cx).value().trim().to_string();
        c.notifications = st.notifications;
        let notif = c.notifications;
        engine.set_config(c);
        self.store.update(cx, |s, _| s.notifications = notif);
    }

    fn add_account(&mut self, p: Provider, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_settings(cx);
        let engine = self.store.read(cx).engine.clone();
        let c = engine.config();
        let ready = match p {
            Provider::Gmail => c.google_ready(),
            Provider::Outlook => c.microsoft_ready(),
        };
        if !ready {
            if self.settings.is_none() {
                self.open_settings(window, cx);
            }
            self.toast(if p == Provider::Gmail { "Paste your Google client ID first" } else { "Paste your Microsoft client ID first" }, cx);
            return;
        }
        self.store.update(cx, |s, cx| {
            s.connecting = true;
            cx.notify();
        });
        engine.add_account(p);
    }

    fn open_signature(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, text) = {
            let st = self.store.read(cx);
            let id = st.filter.account.clone().or_else(|| st.accounts.first().map(|a| a.id.clone())).unwrap_or_default();
            let t = st.signature(&id);
            (id, t)
        };
        if id.is_empty() {
            return;
        }
        let area = cx.new(|cx| TextareaState::new(window, cx));
        area.update(cx, |s, cx| s.set_value(text, window, cx));
        self.sig_edit = Some((id, area));
        cx.notify();
    }

    /// `delay_ts`: Some(unix time) = scheduled send, None = normal send with a 5-second undo window.
    fn send_compose(&mut self, delay_ts: Option<i64>, cx: &mut Context<Self>) {
        let Some(c) = self.compose.take() else { return };
        let draft = Draft {
            account_id: c.account_id.clone(),
            to: c.to.read(cx).value().to_string(),
            subject: c.subject.read(cx).value().to_string(),
            body: c.body.read(cx).value().to_string(),
            reply_to: c.reply_to.clone(),
        };
        if draft.to.trim().is_empty() {
            self.store.update(cx, |s, cx| {
                s.status = Some("Add a recipient first".into());
                cx.notify();
            });
            self.compose = Some(c);
            return;
        }
        let now = midmail_core::now();
        let (delay, scheduled) = match delay_ts {
            Some(ts) => ((ts - now).max(1), true),
            None => (midmail_core::outbox::UNDO_SECS, false),
        };
        let (acc, to, subj) = (draft.account_id.clone(), draft.to.clone(), draft.subject.clone());
        let id = self.store.update(cx, |s, _| s.queue_send(draft, delay, scheduled));
        if let Some(days) = c.remind_days {
            self.store.update(cx, |s, _| {
                s.outbox.add_reminder(&acc, &to, &subj, now, now + days * 86_400);
            });
        }
        if scheduled {
            self.toast_for(format!("Scheduled for {}", util::until_label(now + delay)), None, 3000, cx);
        } else {
            self.toast_for("Sending…", Some(ToastAct::Undo(id)), 5000, cx);
        }
        cx.notify();
    }

    fn toast(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_for(text, None, 2200, cx);
    }

    fn toast_for(&mut self, text: impl Into<String>, act: Option<ToastAct>, ms: u64, cx: &mut Context<Self>) {
        let text = text.into();
        self.toast = Some(text.clone());
        self.toast_act = act;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(ms)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.as_deref() == Some(text.as_str()) {
                    this.toast = None;
                    this.toast_act = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn do_unsubscribe(&mut self, m: &Message, cx: &mut Context<Self>) {
        let engine = self.store.read(cx).engine.clone();
        match extras::unsub_plan(&m.extra) {
            UnsubPlan::OneClick(url) => {
                self.toast("Unsubscribing…", cx);
                let rx = engine.unsubscribe_one_click(url.clone());
                let m = m.clone();
                cx.spawn(async move |this, cx| {
                    let ok = rx.await.unwrap_or(false);
                    let _ = this.update(cx, |this, cx| {
                        if ok {
                            this.store.read(cx).engine.clone().archive(&m);
                            this.store.update(cx, |s, cx| s.reload(cx));
                            this.toast("Unsubscribed. Moved to Done", cx);
                        } else {
                            open_link(&url, cx);
                            this.toast("One click didn't work, opened their page instead", cx);
                        }
                    });
                })
                .detach();
            }
            UnsubPlan::OpenUrl(url) => {
                open_link(&url, cx);
                self.toast("Opened their unsubscribe page", cx);
            }
            UnsubPlan::Mailto { addr, subject } => {
                engine.send(Draft { account_id: m.account_id.clone(), to: addr, subject, body: "unsubscribe".into(), reply_to: None });
                self.toast("Unsubscribe email sent", cx);
            }
            UnsubPlan::None => self.toast("No unsubscribe link in this one", cx),
        }
    }

    fn ask_ai(&mut self, m: &Message, draft_reply: bool, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.store.read(cx).engine.clone();
        if !engine.ai_ready() {
            self.toast("Add anthropic_api_key to config.toml first", cx);
            return;
        }
        let text = format!("From: {}\nSubject: {}\n\n{}", m.from_addr, m.subject, if m.body.is_empty() { m.snippet.clone() } else { midmail_core::html::plain(&m.body) });
        let text: String = text.chars().take(12_000).collect();
        let rx = engine.ask_ai(if draft_reply { midmail_core::ai::REPLY_SYSTEM } else { midmail_core::ai::SUMMARY_SYSTEM }, text);
        self.ai_busy = true;
        cx.notify();
        let m = m.clone();
        cx.spawn_in(window, async move |this, cx| {
            let r = rx.await.unwrap_or_else(|_| Err("cancelled".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.ai_busy = false;
                match r {
                    Ok(t) if draft_reply => {
                        this.open_compose(Some(m.clone()), window, cx);
                        if let Some(c) = &this.compose {
                            let existing = c.body.read(cx).value().to_string();
                            c.body.update(cx, |s, cx| s.set_value(format!("{t}{existing}"), window, cx));
                        }
                    }
                    Ok(t) => this.summary = Some((m.id.clone(), t)),
                    Err(e) => this.toast_for(e.to_string(), None, 4000, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn rsvp(&mut self, m: &Message, accept: bool, cx: &mut Context<Self>) {
        let Some(inv) = &m.extra.invite else { return };
        let to = if inv.organizer.is_empty() { m.from_addr.clone() } else { inv.organizer.clone() };
        let (word, body) = if accept { ("Accepted", "I'll be there.") } else { ("Declined", "Sorry, I can't make it.") };
        let d = Draft { account_id: m.account_id.clone(), to, subject: format!("{word}: {}", inv.title), body: body.into(), reply_to: None };
        self.store.read(cx).engine.clone().send(d);
        self.toast(format!("{word} · reply sent"), cx);
    }

    fn archive(&mut self, m: &Message, cx: &mut Context<Self>) {
        self.store.read(cx).engine.clone().archive(m);
        self.toast("Marked done", cx);
        self.reading = false;
        self.store.update(cx, |s, cx| {
            s.selected = None;
            s.reload(cx)
        });
    }

    fn trash(&mut self, m: &Message, cx: &mut Context<Self>) {
        self.store.read(cx).engine.clone().trash(m);
        self.toast("Moved to trash", cx);
        self.reading = false;
        self.store.update(cx, |s, cx| {
            s.selected = None;
            s.reload(cx)
        });
    }

    // ---------------- pieces ----------------

    fn top_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = cx.theme().clone();
        let st = self.store.read(cx);
        let view = st.filter.view;
        let c = st.counts;
        let chip = st.account_chip();
        let multi = st.accounts.len() > 1;
        let bare = st.accounts.is_empty();

        let tab = |id: &'static str, label: &'static str, n: u32, v: View, active: bool, cx: &mut Context<Self>| {
            let th = th.clone();
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1()
                .rounded_full()
                .cursor_pointer()
                .active(|d| d.opacity(0.7))
                .text_sm()
                .when(active, |d| d.bg(th.list_active).font_weight(FontWeight::SEMIBOLD))
                .when(!active, |d| d.text_color(th.muted_foreground).hover(|d| d.text_color(th.foreground)))
                .child(label)
                .when(n > 0, |d| d.child(div().text_xs().text_color(if active { th.primary } else { th.muted_foreground }).child(n.to_string())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reading = false;
                    this.store.update(cx, |s, cx| s.set_view(v, cx));
                }))
        };

        let ctl = |id: &'static str, gname: &'static str, area: WindowControlArea, th: &gpui_kit::component::theme::Theme| {
            let hover = if matches!(area, WindowControlArea::Close) { hsla(0., 0.8, 0.55, 0.85) } else { th.muted_foreground.opacity(0.18) };
            div()
                .id(id)
                .size(px(26.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(th.muted_foreground)
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .window_control_area(area)
                .child(glyph(gname, 12., th.muted_foreground))
        };

        div()
            .relative()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN_W))
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_4()
                    // room for the window's own – ▢ ✕ on the right
                    .pr(px(120.))
                    .h(px(52.))
                    .when(!bare, |d| {
                        d.child(img(util::wordmark_png(cx.theme().is_dark())).h(px(28.)).w(px(28. * WORDMARK_RATIO)).flex_none().mr_3().mt(px(-3.)))
                            .child(tab("tab-imp", "Important", c.important_unread, View::Important, view == View::Important, cx))
                            .child(tab("tab-oth", "Other", c.other_unread, View::Other, view == View::Other, cx))
                            .child(tab("tab-snz", "Snoozed", c.snoozed, View::Snoozed, view == View::Snoozed, cx))
                    })
                    // empty space = drag the window by it
                    .child(
                        div()
                            .id("drag")
                            .flex_1()
                            .h_full()
                            .window_control_area(WindowControlArea::Drag)
                            // belt and braces: also move the window ourselves (double-click = maximize)
                            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                                if ev.click_count >= 2 {
                                    window.zoom_window();
                                } else {
                                    window.start_window_move();
                                }
                            }),
                    )
                    .when(multi, |d| {
                        d.child(
                            Button::new("acct")
                                .ghost()
                                .small()
                                .label(chip.clone())
                                .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.cycle_account(cx)))),
                        )
                    })
                    .when(!bare, |d| {
                        d.child(div().w(px(220.)).child(Input::new(&self.search)))
                            .when_some(self.store.read(cx).update_ready, |d, b| {
                                d.child(Button::new("upd").small().icon(ic("refresh-cw")).label("Restart to update").tooltip(SharedString::from(format!("Build {b} is downloaded and ready"))).on_click(|_, _, cx| crate::restart(true, cx)))
                            })
                            .child(Button::new("new").primary().small().icon(ic("pen-line")).label("New").on_click(cx.listener(|this, _, window, cx| this.open_compose(None, window, cx))))
                            .child(Button::new("more").ghost().small().label("⋯").on_click(cx.listener(|this, _, _, cx| {
                                this.menu_open = !this.menu_open;
                                cx.notify();
                            })))
                    })
            )
            // window buttons live at the window's own right edge, not inside the centred column
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .right(px(14.))
                    .flex()
                    .gap_1()
                    .child(ctl("w-min", "minus", WindowControlArea::Min, &th))
                    .child(ctl("w-max", "square", WindowControlArea::Max, &th))
                    .child(ctl("w-close", "x", WindowControlArea::Close, &th)),
            )
    }

    fn menu(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let th = cx.theme().clone();
        let st = self.store.read(cx);
        let unread_only = st.filter.unread_only;
        let prefs = st.prefs;
        let status = st.status.clone();
        let item = |id: &'static str, icon: &'static str, label: String, cx: &mut Context<Self>, f: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let th = th.clone();
            div()
                .id(id)
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .active(|d| d.opacity(0.7))
                .text_sm()
                .hover(|d| d.bg(th.list_active))
                .flex()
                .items_center()
                .gap_2()
                .child(glyph(icon, 14., th.muted_foreground))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.menu_open = false;
                    f(this, window, cx);
                    cx.notify();
                }))
        };
        div()
            .id("menu")
            .absolute()
            .top(px(58.))
            .right(px(24.))
            .w(px(220.))
            .p_1()
            .rounded_lg()
            .bg(th.secondary)
            .border_1()
            .border_color(th.border)
            .shadow_lg()
            .occlude()
            .child(item("m-refresh", "refresh-cw", "Refresh now".into(), cx, |this, _, cx| this.store.read(cx).engine.refresh()))
            .child(item(
                "m-unread",
                if unread_only { "check" } else { "circle" },
                "Unread only".into(),
                cx,
                |this, _, cx| this.store.update(cx, |s, cx| s.toggle_unread_only(cx)),
            ))
            .child(div().h(px(1.)).my_1().bg(th.border))
            .child(item("m-wmode", "app-window", format!("Widget: {}", if prefs.desktop_mode { "Desktop" } else { "Floating" }), cx, |this, _, cx| {
                this.store.update(cx, |s, cx| s.set_prefs(|p| p.desktop_mode = !p.desktop_mode, cx))
            }))
            .when(prefs.desktop_mode, |d| {
                d.child(item("m-wkeep", if prefs.keep_expanded { "check" } else { "circle" }, "Keep widget expanded".to_string(), cx, |this, _, cx| {
                    this.store.update(cx, |s, cx| s.set_prefs(|p| p.keep_expanded = !p.keep_expanded, cx))
                }))
                .child(item("m-wtop", if prefs.desktop_on_top { "check" } else { "circle" }, "Widget always on top".to_string(), cx, |this, _, cx| {
                    this.store.update(cx, |s, cx| s.set_prefs(|p| p.desktop_on_top = !p.desktop_on_top, cx))
                }))
            })
            .child(div().h(px(1.)).my_1().bg(th.border))
            .child(item("m-config", "settings", "Settings".into(), cx, |this, window, cx| this.open_settings(window, cx)))
            .child(item("m-gmail", "plus", "Add Gmail".into(), cx, |this, window, cx| this.add_account(Provider::Gmail, window, cx)))
            .child(item("m-outlook", "plus", "Add Outlook".into(), cx, |this, window, cx| this.add_account(Provider::Outlook, window, cx)))
            .child(item("m-sig", "pen-line", "Signature…".into(), cx, |this, window, cx| this.open_signature(window, cx)))
            .child(item("m-quit", "x", "Quit midmail (Ctrl+Q)".into(), cx, |_, _, cx| cx.quit()))
            .when_some(status, |d, s| d.child(div().px_3().py_2().text_xs().text_color(th.muted_foreground).child(s)))
            .with_animation("menu-in", glide(260), |el, t| el.opacity(t).mt(px(-8. * (1. - t))))
    }

    fn list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let st = self.store.read(cx);
        let count = st.messages.len();
        let view = st.filter.view;
        let searching = !st.filter.query.trim().is_empty();

        if count == 0 {
            let text = if searching {
                "No results"
            } else {
                match view {
                    View::Important => "Inbox zero. Nothing needs you.",
                    View::Other => "Nothing in Other",
                    View::Snoozed => "Nothing snoozed",
                }
            };
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .gap_2()
                .items_center()
                .justify_center()
                .text_color(th.muted_foreground)
                .child(img(if cx.theme().is_dark() { util::wordmark_light_path() } else { util::wordmark_path() }).w(px(220.)).opacity(0.9))
                .child(text)
                .into_any_element();
        }

        let list = uniform_list(
            "messages",
            count,
            cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _w, cx| {
                let th = cx.theme().clone();
                let st = this.store.read(cx);
                let multi = st.accounts.len() > 1;
                let items: Vec<Message> = range.filter_map(|i| st.messages.get(i).cloned()).collect();
                items
                    .into_iter()
                    .map(|m| {
                        let th = th.clone();
                        let grp = SharedString::from(format!("row-{}", m.id));
                        let open_id = m.id.clone();
                        let (m_arch, m_snz, m_trash, m_un, m_pin, m_mute) = (m.clone(), m.clone(), m.clone(), m.clone(), m.clone(), m.clone());
                        let drag_m = m.clone();
                        let ctx_m = m.clone();
                        let pills = labels::labels(&m);
                        let dark = th.is_dark();
                        // the hovered row's colour, made opaque, for the action strip behind the buttons
                        let hover_solid = th.background.blend(th.list_active).alpha(1.);
                        let has_att = !m.extra.attachments.is_empty();
                        let snoozed = m.snoozed_until > midmail_core::now();
                        let weight = if m.unread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
                        let when = if snoozed { util::until_label(m.snoozed_until) } else { util::short_time(m.date) };
                        let hint = m.snippet.clone();
                        let acct = if multi { Some(this.store.read(cx).account_label(&m.account_id)) } else { None };

                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .group(grp.clone())
                                    .w_full()
                                    .max_w(px(COLUMN_W))
                                    .h(px(52.))
                                    .px_4()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .rounded_lg()
                                    .hover(|d| d.bg(th.list_active))
                                    // click target = the content, so the hover buttons never double-fire
                                    .child(
                                        div()
                                            .id(SharedString::from(m.id.clone()))
                                            .flex_1()
                                            .h_full()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .overflow_hidden()
                                            .cursor_pointer()
                .active(|d| d.opacity(0.7))
                                            .on_drag(DragRow(drag_m), |r, _, _, cx| cx.new(|_| Ghost(r.0.subject.clone())))
                                            .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                this.ctx_menu = Some((ctx_m.clone(), ev.position));
                                                cx.stop_propagation();
                                                cx.notify();
                                            }))
                                            .child(div().size(px(8.)).flex_none().rounded_full().when(m.unread, |d| d.bg(hsla(0.72, 0.8, 0.62, 1.))))
                                            .child(avatar::avatar(&m, 30., cx))
                                            .child(
                                                div()
                                                    .w(px(150.))
                                                    .flex_none()
                                                    .truncate()
                                                    .text_sm()
                                                    .font_weight(weight)
                                                    .child(m.sender_display().to_string()),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .text_sm()
                                                    .when(m.pinned, |d| d.child(div().id(SharedString::from(format!("pin-{}", m.id))).flex_none().tooltip(tip("Pinned: stays at the top")).child(glyph("pin", 13., hsla(0.88, 0.8, 0.6, 1.)))))
                                                    .when(m.muted, |d| d.child(div().id(SharedString::from(format!("mu-{}", m.id))).flex_none().tooltip(tip("Muted: this thread skips Important")).child(glyph("bell-off", 13., th.muted_foreground))))
                                                    .child(div().max_w(relative(0.62)).flex_none().truncate().font_weight(weight).child(m.subject.clone()))
                                                    .children(pills.into_iter().enumerate().map(|(i, l)| {
                                                        div()
                                                            .id(SharedString::from(format!("pill-{}-{i}", m.id)))
                                                            .flex_none()
                                                            .px_2()
                                                            .rounded_full()
                                                            .text_xs()
                                                            .bg(if dark { hsla(l.hue, 0.45, 0.24, 1.) } else { hsla(l.hue, 0.75, 0.90, 1.) })
                                                            .text_color(if dark { hsla(l.hue, 0.8, 0.82, 1.) } else { hsla(l.hue, 0.65, 0.30, 1.) })
                                                            .tooltip(tip(l.tip))
                                                            .child(l.name)
                                                    }))
                                                    .when(has_att, |d| d.child(glyph("paperclip", 13., th.muted_foreground)))
                                                    .child(div().flex_1().min_w_0().truncate().text_color(th.muted_foreground).child(hint)),
                                            )
                                            .when_some(acct, |d, a| d.child(div().w(px(ACCT_W)).flex_none().truncate().text_xs().text_color(th.muted_foreground).child(a)))
                                            .on_click(cx.listener(move |this, _, window, cx| this.select_message(&open_id, window, cx))),
                                    )
                                    // right side: time, swapped for quick actions on hover
                                    .child(
                                        div()
                                            .relative()
                                            .w(px(DATE_W))
                                            .h_full()
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_end()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(th.muted_foreground)
                                                    .group_hover(grp.clone(), |s| s.invisible())
                                                    .child(when),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .right_0()
                                                    .top_0()
                                                    .bottom_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .pl_1()
                                                    .pr_1()
                                                    .bg(hover_solid)
                                                    .invisible()
                                                    .group_hover(grp.clone(), |s| s.visible())
                                                    // text under the buttons fades out instead of colliding with them
                                                    .child(div().absolute().top_0().bottom_0().left(px(-72.)).w(px(72.)).bg(linear_gradient(90., linear_color_stop(hover_solid.opacity(0.), 0.), linear_color_stop(hover_solid, 1.))))
                                                    .when(!snoozed, |d| {
                                                        d.child(Button::new(SharedString::from(format!("pn-{}", m.id))).ghost().small().icon(ic(if m.pinned { "pin-off" } else { "pin" })).tooltip(if m.pinned { "Unpin" } else { "Pin to top" }).on_click(cx.listener(move |this, _, _, cx| {
                                                            let on = !m_pin.pinned;
                                                            this.store.update(cx, |s, cx| s.pin(&m_pin, on, cx))
                                                        })))
                                                            .child(Button::new(SharedString::from(format!("mt-{}", m.id))).ghost().small().icon(ic(if m.muted { "bell" } else { "bell-off" })).tooltip(if m.muted { "Unmute thread" } else { "Mute thread: its replies skip Important and stop pinging you" }).on_click(cx.listener(move |this, _, _, cx| {
                                                                let on = !m_mute.muted;
                                                                this.store.update(cx, |s, cx| s.mute(&m_mute, on, cx));
                                                                this.toast(if on { "Thread muted" } else { "Thread unmuted" }, cx);
                                                            })))
                                                            .child(Button::new(SharedString::from(format!("a-{}", m.id))).ghost().small().icon(ic("check")).tooltip("Mark done (archive)").on_click(cx.listener(move |this, _, _, cx| this.archive(&m_arch, cx))))
                                                            .child(Button::new(SharedString::from(format!("s-{}", m.id))).ghost().small().icon(ic("alarm-clock")).tooltip("Snooze: hide it until later").on_click(cx.listener(move |this, _, _, cx| {
                                                                this.snooze_for = Some(m_snz.clone());
                                                                cx.notify();
                                                            })))
                                                            .child(Button::new(SharedString::from(format!("t-{}", m.id))).ghost().small().icon(ic("trash")).tooltip("Move to trash").on_click(cx.listener(move |this, _, _, cx| this.trash(&m_trash, cx))))
                                                    })
                                                    .when(snoozed, |d| {
                                                        d.child(Button::new(SharedString::from(format!("u-{}", m.id))).ghost().small().icon(ic("undo-2")).label("Unsnooze").tooltip("Bring it back to your inbox now").on_click(cx.listener(move |this, _, _, cx| {
                                                            this.store.update(cx, |s, cx| s.unsnooze(&m_un, cx))
                                                        })))
                                                    }),
                                            ),
                                    ),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list_scroll)
        .flex_1();

        // column titles: click to sort, click again to flip
        let multi = self.store.read(cx).accounts.len() > 1;
        let (by, desc) = self.store.read(cx).sort;
        let col = |id: &'static str, label: &'static str, key: SortBy, cx: &mut Context<Self>| {
            let active = by == key;
            let th = th.clone();
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .hover(|d| d.text_color(th.foreground))
                .active(|d| d.opacity(0.6))
                .when(active, |d| d.text_color(th.foreground).font_weight(FontWeight::SEMIBOLD))
                .tooltip(tip("Sort by this column (click again to flip)"))
                .child(label)
                .when(active, |d| d.child(glyph(if desc { "arrow-down" } else { "arrow-up" }, 11., th.foreground)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.list_smooth.reset();
                    this.store.update(cx, |s, cx| s.sort_by(key, cx));
                }))
        };
        let header = div()
            .w_full()
            .h(px(30.))
            .px_4()
            .flex()
            .items_center()
            .gap_3()
            .text_xs()
            .text_color(th.muted_foreground)
            .border_b_1()
            .border_color(th.border.opacity(0.6))
            // dot + avatar
            .child(div().w(px(8. + 12. + 30.)).flex_none())
            .child(div().w(px(150.)).flex_none().child(col("h-from", "From", SortBy::From, cx)))
            .child(div().flex_1().child(col("h-subj", "Subject", SortBy::Subject, cx)))
            .when(multi, |d| d.child(div().w(px(ACCT_W)).flex_none().child("Account")))
            .child(div().w(px(DATE_W)).flex_none().flex().justify_end().child(col("h-date", "Date", SortBy::Date, cx)));

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("list-wrap")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        if this.list_smooth.wheel(ev) {
                            cx.notify();
                        }
                    }))
                    .child(list),
            )
            .into_any_element()
    }

    fn reader(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let Some(m) = self.store.read(cx).selected.clone() else {
            self.reading = false;
            return div().into_any_element();
        };
        let code = otp::extract(&m.subject, &format!("{}\n{}", m.snippet, midmail_core::html::plain(&m.body)), &m.from_name, &m.from_addr);
        let body = if m.body.is_empty() { m.snippet.clone() } else { midmail_core::html::readable(&m.body) };
        let (m_reply, m_arch, m_snz, m_trash, m_unread) = (m.clone(), m.clone(), m.clone(), m.clone(), m.clone());
        let (m_pin, m_mute, m_unsub, m_sum, m_ai, m_yes, m_no) = (m.clone(), m.clone(), m.clone(), m.clone(), m.clone(), m.clone(), m.clone());
        let plan = extras::unsub_plan(&m.extra);
        let summary = self.summary.clone().filter(|(id, _)| *id == m.id).map(|(_, t)| t);
        let ai_busy = self.ai_busy;
        let atts = m.extra.attachments.clone();
        let invite = m.extra.invite.clone();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN_W))
                    .px_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(Button::new("back").ghost().small().icon(ic("arrow-left")).label("Back").tooltip("Esc").on_click(cx.listener(|this, _, window, cx| this.close_all(window, cx))))
                    .child(div().flex_1())
                    .child(Button::new("sum").ghost().small().icon(ic("sparkles")).label(if ai_busy { "…" } else { "Summary" }).tooltip("One-line AI summary (needs an Anthropic API key in config.toml)").on_click(cx.listener(move |this, _, window, cx| this.ask_ai(&m_sum, false, window, cx))))
                    .child(Button::new("aireply").ghost().small().icon(ic("sparkles")).label("Draft").tooltip("AI writes a reply for you to edit before sending").on_click(cx.listener(move |this, _, window, cx| this.ask_ai(&m_ai, true, window, cx))))
                    .when(plan != UnsubPlan::None, |d| d.child(Button::new("unsub").ghost().small().icon(ic("ban")).label("Unsubscribe").tooltip("Asks the sender to stop emailing you, then moves this to Done").on_click(cx.listener(move |this, _, _, cx| this.do_unsubscribe(&m_unsub, cx)))))
                    .child(Button::new("pin").ghost().small().icon(ic(if m.pinned { "pin-off" } else { "pin" })).tooltip(if m.pinned { "Unpin" } else { "Pin to the top of your list" }).on_click(cx.listener(move |this, _, _, cx| {
                        let on = !m_pin.pinned;
                        this.store.update(cx, |s, cx| s.pin(&m_pin, on, cx));
                    })))
                    .child(Button::new("mute").ghost().small().icon(ic(if m.muted { "bell" } else { "bell-off" })).tooltip(if m.muted { "Unmute this thread" } else { "Mute thread: new replies skip Important and stay quiet" }).on_click(cx.listener(move |this, _, _, cx| {
                        let on = !m_mute.muted;
                        this.store.update(cx, |s, cx| s.mute(&m_mute, on, cx));
                        this.toast(if on { "Thread muted" } else { "Thread unmuted" }, cx);
                    })))
                    .child(Button::new("reply").primary().small().icon(ic("reply")).label("Reply").tooltip("Reply").on_click(cx.listener(move |this, _, window, cx| {
                        this.open_compose(Some(m_reply.clone()), window, cx)
                    })))
                    .child(Button::new("archive").ghost().small().icon(ic("check")).label("Done").tooltip("Archive it: gone from the inbox, still searchable").on_click(cx.listener(move |this, _, _, cx| this.archive(&m_arch, cx))))
                    .child(Button::new("snooze").ghost().small().icon(ic("alarm-clock")).label("Snooze").tooltip("Hide it until you pick a time").on_click(cx.listener(move |this, _, _, cx| {
                        this.snooze_for = Some(m_snz.clone());
                        cx.notify();
                    })))
                    .child(Button::new("trash").ghost().small().icon(ic("trash")).tooltip("Move to trash").on_click(cx.listener(move |this, _, _, cx| this.trash(&m_trash, cx))))
                    .child(Button::new("unread").ghost().small().icon(ic("mail")).tooltip("Mark as unread and go back").on_click(cx.listener(move |this, _, _, cx| {
                        this.store.read(cx).engine.clone().mark_read(&m_unread, false);
                        this.reading = false;
                        this.store.update(cx, |s, cx| {
                            s.selected = None;
                            s.reload(cx)
                        });
                    }))),
            )
            .child(
                div()
                    .id("reader-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.reader_smooth.handle)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        if this.reader_smooth.wheel(ev) {
                            cx.notify();
                        }
                    }))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .max_w(px(760.))
                            .px_6()
                            .py_4()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(m.subject.clone()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(avatar::avatar(&m, 40., cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(m.sender_display().to_string()))
                                            .child(div().text_xs().text_color(th.muted_foreground).child(format!("{}  ·  to {}", m.from_addr, m.to_addrs))),
                                    )
                                    .child(div().text_xs().text_color(th.muted_foreground).child(util::full_time(m.date))),
                            )
                            .when_some(summary, |d, t| {
                                d.child(div().px_3().py_2().rounded_lg().bg(hsla(0.72, 0.8, 0.62, 0.14)).text_sm().child(t.clone()))
                            })
                            .when_some(invite, |d, inv| {
                                d.child(
                                    div()
                                        .p_3()
                                        .rounded_xl()
                                        .bg(th.secondary)
                                        .border_1()
                                        .border_color(th.border)
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(glyph("calendar", 26., hsla(0.72, 0.6, 0.5, 1.)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .child(div().font_weight(FontWeight::SEMIBOLD).child(inv.title.clone()))
                                                .child(div().text_xs().text_color(th.muted_foreground).child(format!("{}{}", util::full_time(inv.start), if inv.location.is_empty() { String::new() } else { format!("  ·  {}", inv.location) }))),
                                        )
                                        .child(Button::new("rsvp-yes").primary().small().label("Accept").tooltip("Emails the organizer \"Accepted\". Your calendar doesn't update by itself yet").on_click(cx.listener(move |this, _, _, cx| this.rsvp(&m_yes, true, cx))))
                                        .child(Button::new("rsvp-no").ghost().small().label("Decline").tooltip("Emails the organizer \"Declined\"").on_click(cx.listener(move |this, _, _, cx| this.rsvp(&m_no, false, cx)))),
                                )
                            })
                            .when(!atts.is_empty(), |d| {
                                // attachment cards ("Attachment cards"): a real preview (image, or Explorer's own
                                // thumbnail for PDFs / Office files) with the name under it; click = big preview
                                d.child(div().flex().flex_wrap().gap_3().children(atts.iter().enumerate().map(|(i, a)| {
                                    let path = a.path.clone();
                                    let preview = if a.path.is_empty() {
                                        None
                                    } else if a.is_image() {
                                        Some(std::path::PathBuf::from(&a.path))
                                    } else {
                                        let t = crate::thumb::thumb_path(std::path::Path::new(&a.path));
                                        if t.is_file() {
                                            Some(t)
                                        } else {
                                            self.want_thumb(a.path.clone(), cx);
                                            None
                                        }
                                    };
                                    let name = a.name.clone();
                                    let size = util::size_label(a.size);
                                    let aicon = if a.is_image() { "image" } else { "paperclip" };
                                    let pv = preview.clone();
                                    div()
                                        .id(SharedString::from(format!("att-{i}")))
                                        .w(px(196.))
                                        .rounded_xl()
                                        .overflow_hidden()
                                        .border_1()
                                        .border_color(th.border)
                                        .bg(th.secondary)
                                        .cursor_pointer()
                                        .hover(|d| d.border_color(th.muted_foreground.opacity(0.5)))
                                        .active(|d| d.opacity(0.8))
                                        .tooltip(tip("Click to preview"))
                                        .child(match preview {
                                            Some(p) => img(p).w_full().h(px(128.)).object_fit(ObjectFit::Cover).into_any_element(),
                                            None => div().w_full().h(px(128.)).flex().items_center().justify_center().child(glyph(aicon, 34., th.muted_foreground)).into_any_element(),
                                        })
                                        .child(
                                            div()
                                                .px_3()
                                                .py_2()
                                                .flex()
                                                .flex_col()
                                                .child(div().text_sm().truncate().child(name.clone()))
                                                .child(div().text_xs().text_color(th.muted_foreground).child(size)),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if path.is_empty() {
                                                this.toast("Too big to keep offline", cx);
                                            } else {
                                                this.lightbox = Some((name.clone(), path.clone(), pv.clone()));
                                                cx.notify();
                                            }
                                        }))
                                })))
                            })
                            .when_some(code, |d, o| {
                                let c = o.code.clone();
                                d.child(div().flex().child(
                                    Button::new("copy-code")
                                        .primary()
                                        .large()
                                        .icon(ic("copy"))
                                        .label(o.code.clone())
                                        .tooltip("Copy the code")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(c.clone()));
                                            this.toast("Code copied", cx);
                                        })),
                                ))
                            })
                            .child(rich_body(&body, {
                                let v = cx.entity().downgrade();
                                std::rc::Rc::new(move |url: String, pos: Point<Pixels>, _: &mut Window, cx: &mut App| {
                                    let _ = v.update(cx, |this, cx| {
                                        this.link_menu = Some((url, pos));
                                        cx.notify();
                                    });
                                })
                            })),
                    ),
            )
            .into_any_element()
    }

    fn compose_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let c = self.compose.as_ref().unwrap();
        let from = self.store.read(cx).account_label(&c.account_id);
        let remind = c.remind_days;
        let later_open = c.later_open;
        let presets = util::snooze_presets(chrono::Local::now());
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(760.))
                    .px_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .child(Button::new("c-back").ghost().small().icon(ic("arrow-left")).label("Discard").on_click(cx.listener(|this, _, window, cx| this.close_all(window, cx))))
                            .child(div().flex_1().text_center().text_xs().text_color(th.muted_foreground).child(format!("from {from}")))
                            .child(
                                Button::new("remind")
                                    .ghost()
                                    .small()
                                    .icon(ic("bell")).label(match remind { Some(d) => format!("{d}d"), None => String::new() })
                                    .tooltip("Remind me if they don't reply. Click to cycle 2, 3, 7 days or off")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(c) = this.compose.as_mut() {
                                            c.remind_days = match c.remind_days { None => Some(2), Some(2) => Some(3), Some(3) => Some(7), _ => None };
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(Button::new("later").ghost().small().icon(ic("clock")).label("Later").tooltip("Schedule it: pick when it goes out").on_click(cx.listener(|this, _, _, cx| {
                                if let Some(c) = this.compose.as_mut() {
                                    c.later_open = !c.later_open;
                                }
                                cx.notify();
                            })))
                            .child(Button::new("send").primary().small().icon(ic("send")).label("Send").tooltip("Sends in 5 seconds. You can undo until then").on_click(cx.listener(|this, _, _, cx| this.send_compose(None, cx)))),
                    )
                    .when(later_open, |d| {
                        d.child(div().flex().gap_2().flex_wrap().children(presets.into_iter().enumerate().map(|(i, (label, detail, ts))| {
                            Button::new(SharedString::from(format!("sl-{i}"))).small().label(format!("{label}  ·  {detail}")).on_click(cx.listener(move |this, _, _, cx| this.send_compose(Some(ts), cx)))
                        })))
                    })
                    .child(Input::new(&c.to))
                    .child(Input::new(&c.subject))
                    .child(Textarea::new(&c.body).h(px(420.))),
            )
            .into_any_element()
    }

    fn snooze_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let Some(m) = self.snooze_for.clone() else { return div().into_any_element() };
        let presets = util::snooze_presets(chrono::Local::now());
        div()
            .id("snooze-modal")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.30))
            .occlude()
            .child(
                div()
                    .id("snooze-card")
                    .w(px(340.))
                    .p_2()
                    .rounded_xl()
                    .bg(th.secondary)
                    .border_1()
                    .border_color(th.border)
                    .shadow_lg()
                    .child(div().px_3().py_2().text_sm().font_weight(FontWeight::SEMIBOLD).child("Snooze until…"))
                    .children(presets.into_iter().map(|(label, detail, ts)| {
                        let th = th.clone();
                        let m = m.clone();
                        div()
                            .id(label)
                            .flex()
                            .justify_between()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .cursor_pointer()
                .active(|d| d.opacity(0.7))
                            .text_sm()
                            .hover(|d| d.bg(th.list_active))
                            .child(label)
                            .child(div().text_color(th.muted_foreground).child(detail))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.snooze_for = None;
                                this.reading = false;
                                this.store.update(cx, |s, cx| s.snooze(&m, ts, cx));
                                this.toast(format!("Snoozed until {}", util::until_label(ts)), cx);
                            }))
                    }))
                    .child(
                        div()
                            .id("snz-cancel")
                            .px_3()
                            .py_2()
                            .text_sm()
                            .text_color(th.muted_foreground)
                            .cursor_pointer()
                .active(|d| d.opacity(0.7))
                            .child("Cancel  (Esc)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.snooze_for = None;
                                cx.notify();
                            })),
                    )
                    .with_animation("snz-card", glide(360), |el, t| el.mt(px(16. * (1. - t)))),
            )
            .with_animation("snz-in", glide(240), |el, t| el.opacity(t))
            .into_any_element()
    }

    /// Ask Windows for a thumbnail of an attachment once, off the UI thread.
    fn want_thumb(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.thumbs_asked.insert(path.clone()) {
            return;
        }
        let task = cx.background_executor().spawn(async move { crate::thumb::shell_thumbnail(std::path::Path::new(&path), 1024) });
        cx.spawn(async move |this, cx| {
            if task.await.is_some() {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// "Attachment preview": the file large, over everything.
    fn lightbox_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let Some((name, path, preview)) = self.lightbox.clone() else { return div().into_any_element() };
        div()
            .id("lightbox")
            .absolute()
            .inset_0()
            .occlude()
            .bg(black().opacity(0.72))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .p_8()
            .on_click(cx.listener(|this, _, _, cx| {
                this.lightbox = None;
                cx.notify();
            }))
            .child(match preview {
                Some(p) => img(p).max_w(relative(0.9)).max_h(relative(0.78)).object_fit(ObjectFit::Contain).rounded_lg().into_any_element(),
                None => div().p_8().rounded_xl().bg(th.secondary).child(glyph("paperclip", 48., th.muted_foreground)).into_any_element(),
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().text_sm().text_color(white()).child(name))
                    .child(Button::new("lb-open").small().primary().icon(ic("external-link")).label("Open").on_click(move |_, _, _| util::open_path(std::path::Path::new(&path))))
                    .child(Button::new("lb-close").small().ghost().icon(ic("x")).tooltip("Esc").on_click(cx.listener(|this, _, _, cx| {
                        this.lightbox = None;
                        cx.notify();
                    }))),
            )
            .with_animation("lb-in", glide(220), |el, t| el.opacity(t))
            .into_any_element()
    }

    /// The right-click menu on a row ("Row menu").
    fn row_menu(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let Some((m, pos)) = self.ctx_menu.clone() else { return div().into_any_element() };
        let tomorrow = util::snooze_presets(chrono::Local::now()).into_iter().find(|(l, _, _)| l.to_lowercase().contains("tomorrow")).map(|x| x.2);
        let has_unsub = extras::unsub_plan(&m.extra) != UnsubPlan::None;
        type Act = Box<dyn Fn(&mut MailView, &Message, &mut Window, &mut Context<MailView>)>;
        let mut items: Vec<(&'static str, &'static str, Act)> = vec![
            ("Open", "mail", Box::new(|t, m, w, cx| t.select_message(&m.id, w, cx))),
            ("Reply", "reply", Box::new(|t, m, w, cx| t.open_compose(Some(m.clone()), w, cx))),
            (if m.unread { "Mark as read" } else { "Mark as unread" }, "circle", Box::new(|t, m, _, cx| {
                t.store.read(cx).engine.clone().mark_read(m, m.unread);
                t.store.update(cx, |s, cx| s.reload(cx));
            })),
            ("Done", "check", Box::new(|t, m, _, cx| t.archive(m, cx))),
            ("Snooze until tomorrow", "alarm-clock", Box::new(move |t, m, _, cx| {
                if let Some(ts) = tomorrow {
                    t.store.update(cx, |s, cx| s.snooze(m, ts, cx));
                    t.toast("Snoozed until tomorrow", cx);
                }
            })),
            (if m.pinned { "Unpin" } else { "Pin to top" }, if m.pinned { "pin-off" } else { "pin" }, Box::new(|t, m, _, cx| t.store.update(cx, |s, cx| s.pin(m, !m.pinned, cx)))),
            (if m.muted { "Unmute thread" } else { "Mute thread" }, if m.muted { "bell" } else { "bell-off" }, Box::new(|t, m, _, cx| t.store.update(cx, |s, cx| s.mute(m, !m.muted, cx)))),
            ("Copy sender address", "copy", Box::new(|t, m, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(m.from_addr.clone()));
                t.toast("Address copied", cx);
            })),
        ];
        if has_unsub {
            items.push(("Unsubscribe", "ban", Box::new(|t, m, _, cx| t.do_unsubscribe(m, cx))));
        }
        items.push(("Move to trash", "trash", Box::new(|t, m, _, cx| t.trash(m, cx))));
        let items: Vec<(&'static str, &'static str, std::rc::Rc<Act>)> = items.into_iter().map(|(a, b, c)| (a, b, std::rc::Rc::new(c))).collect();
        deferred(
            anchored().position(pos).snap_to_window_with_margin(px(8.)).child(
                div()
                    .id("row-menu")
                    .occlude()
                    .w(px(230.))
                    .p_1()
                    .rounded_xl()
                    .bg(th.popover)
                    .border_1()
                    .border_color(th.border)
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.ctx_menu = None;
                        cx.notify();
                    }))
                    .children(items.into_iter().enumerate().map(|(i, (label, icon, act))| {
                        let m = m.clone();
                        let th = th.clone();
                        let danger = label == "Move to trash";
                        div()
                            .id(SharedString::from(format!("rm-{i}")))
                            .px_2()
                            .py(px(6.))
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_sm()
                            .cursor_pointer()
                            .when(danger, |d| d.text_color(hsla(0.0, 0.75, 0.6, 1.)))
                            .hover(|d| d.bg(th.list_active))
                            .active(|d| d.opacity(0.7))
                            .child(glyph(icon, 14., if danger { hsla(0.0, 0.75, 0.6, 1.) } else { th.muted_foreground }))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.ctx_menu = None;
                                act(this, &m, window, cx);
                                cx.notify();
                            }))
                    }))
                    .with_animation("row-menu-in", glide(160), |el, t| el.opacity(t).mt(px(-4. * (1. - t)))),
            ),
        )
        .into_any_element()
    }

    fn link_menu_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let Some((url, pos)) = self.link_menu.clone() else { return div().into_any_element() };
        let item = |i: usize, label: &'static str, icon: &'static str| {
            let th = th.clone();
            div()
                .id(SharedString::from(format!("lm-{i}")))
                .px_2()
                .py(px(6.))
                .rounded_lg()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .cursor_pointer()
                .hover(|d| d.bg(th.list_active))
                .active(|d| d.opacity(0.7))
                .child(glyph(icon, 14., th.muted_foreground))
                .child(label)
        };
        let (u1, u2) = (url.clone(), url.clone());
        deferred(
            anchored().position(pos).snap_to_window_with_margin(px(8.)).child(
                div()
                    .id("link-menu")
                    .occlude()
                    .w(px(250.))
                    .p_1()
                    .rounded_xl()
                    .bg(th.popover)
                    .border_1()
                    .border_color(th.border)
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.link_menu = None;
                        cx.notify();
                    }))
                    .child(div().px_2().pt_1().pb(px(6.)).text_xs().text_color(th.muted_foreground).truncate().child(short_url(&url)))
                    .child(item(0, "Open link", "external-link").on_click(cx.listener(move |this, _, _, cx| {
                        this.link_menu = None;
                        open_link(&u1, cx);
                        cx.notify();
                    })))
                    .child(item(1, "Copy link", "copy").on_click(cx.listener(move |this, _, _, cx| {
                        this.link_menu = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(u2.clone()));
                        this.toast("Link copied", cx);
                        cx.notify();
                    })))
                    .with_animation("link-menu-in", glide(160), |el, t| el.opacity(t).mt(px(-4. * (1. - t)))),
            ),
        )
        .into_any_element()
    }

    fn signature_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let Some((acc, area)) = self.sig_edit.as_ref() else { return div().into_any_element() };
        let label = self.store.read(cx).account_label(acc);
        let area = area.clone();
        div()
            .id("sig-modal")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.30))
            .occlude()
            .child(
                div()
                    .id("sig-card")
                    .w(px(420.))
                    .p_4()
                    .rounded_xl()
                    .bg(th.secondary)
                    .border_1()
                    .border_color(th.border)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Signature"))
                    .child(div().text_xs().text_color(th.muted_foreground).child(format!("Added to new messages and replies from {label}")))
                    .child(Textarea::new(&area).h(px(140.)))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new("sig-cancel").ghost().small().label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                                this.sig_edit = None;
                                cx.notify();
                            })))
                            .child(Button::new("sig-save").primary().small().label("Save").on_click(cx.listener(|this, _, _, cx| {
                                if let Some((acc, area)) = this.sig_edit.take() {
                                    let text = area.read(cx).value().to_string();
                                    this.store.update(cx, |s, _| s.set_signature(&acc, text));
                                    this.toast("Signature saved", cx);
                                }
                                cx.notify();
                            }))),
                    ),
            )
            .with_animation("sig-in", glide(260), |el, t| el.opacity(t))
            .into_any_element()
    }

    /// Drop targets that rise while a row is being dragged.
    fn drop_zones(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let tomorrow = util::snooze_presets(chrono::Local::now()).into_iter().find(|(l, _, _)| l.to_lowercase().contains("tomorrow")).map(|x| x.2);
        let zone = |id: &'static str, icon: &'static str, label: &'static str, hint: &'static str| {
            div()
                .id(id)
                .flex_1()
                .h(px(64.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .rounded_xl()
                .border_1()
                .border_color(th.border)
                .bg(th.background.opacity(0.92))
                .shadow_lg()
                .tooltip(tip(hint))
                .drag_over::<DragRow>(|d, _, _, _| d.bg(hsla(0.72, 0.85, 0.62, 0.25)).border_color(hsla(0.72, 0.8, 0.62, 1.)))
                .flex_row()
                .gap_2()
                .child(glyph(icon, 16., th.foreground))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(label))
        };
        div()
            .id("drop-zones")
            .absolute()
            .bottom(px(20.))
            .left(px(40.))
            .right(px(40.))
            .flex()
            .gap_3()
            .child(zone("dz-done", "check", "Done", "Drop to archive").on_drop(cx.listener(|this, r: &DragRow, _, cx| this.archive(&r.0, cx))))
            .child(zone("dz-snooze", "alarm-clock", "Tomorrow", "Drop to snooze until tomorrow").on_drop(cx.listener(move |this, r: &DragRow, _, cx| {
                if let Some(ts) = tomorrow {
                    this.store.update(cx, |s, cx| s.snooze(&r.0, ts, cx));
                    this.toast("Snoozed until tomorrow", cx);
                }
            })))
            .child(zone("dz-pin", "pin", "Pin", "Drop to pin to the top").on_drop(cx.listener(|this, r: &DragRow, _, cx| {
                this.store.update(cx, |s, cx| s.pin(&r.0, true, cx));
                this.toast("Pinned", cx);
            })))
            .child(zone("dz-trash", "trash", "Trash", "Drop to move to trash").on_drop(cx.listener(|this, r: &DragRow, _, cx| this.trash(&r.0, cx))))
            .with_animation("dz-in", glide(300), |el, t| el.opacity(t).mt(px(24. * (1. - t))))
            .into_any_element()
    }

    fn onboarding(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let cfg = self.store.read(cx).engine.config();
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(img(if cx.theme().is_dark() { util::wordmark_light_path() } else { util::wordmark_path() }).w(px(260.)))
            .child(div().text_color(th.muted_foreground).child("Connect an account. That's the whole setup."))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Button::new("ob-gmail").primary().label("Add Gmail").on_click(cx.listener(|this, _, window, cx| this.add_account(Provider::Gmail, window, cx))))
                    .child(Button::new("ob-outlook").label("Add Outlook").on_click(cx.listener(|this, _, window, cx| this.add_account(Provider::Outlook, window, cx))))
                    .child(Button::new("ob-settings").ghost().icon(ic("settings")).tooltip("Settings").on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))),
            )
            .when(!cfg.google_ready() && !cfg.microsoft_ready(), |d| {
                d.child(div().max_w(px(480.)).text_xs().text_color(th.muted_foreground).child("First run: open Settings and paste your Google or Microsoft client ID (one time)."))
            })
            .into_any_element()
    }

    /// writing an email: not a moment to restart for an update
    pub fn busy(&self) -> bool {
        self.compose.is_some()
    }

    /// Settings → Appearance, under "Translucent glass": how see-through, and the tint.
    fn glass_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let prefs = self.store.read(cx).prefs;
        let pct = (prefs.glass_clear * 100.).round() as i32;
        let swatches: [(&'static str, Option<f32>); 8] = [
            ("midnite", None),
            ("Pink", Some(0.9)),
            ("Purple", Some(0.76)),
            ("Blue", Some(0.6)),
            ("Teal", Some(0.48)),
            ("Green", Some(0.36)),
            ("Amber", Some(0.1)),
            ("Red", Some(0.0)),
        ];
        let row = |label: &'static str| div().w(px(92.)).flex_none().text_sm().text_color(th.muted_foreground).child(label);
        div()
            .flex()
            .flex_col()
            .gap_3()
            .pl_8()
            .pr_2()
            .py_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().id("lbl-clear").child(row("See-through")).tooltip(tip("Left: more solid. Right: more of your blurred desktop shows through")))
                    .child(div().flex_1().child(Slider::new(&self.clear_slider)))
                    .child(div().w(px(40.)).text_right().text_sm().text_color(th.muted_foreground).child(format!("{pct}%"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(row("Tint"))
                    .child(div().flex().flex_wrap().gap_2().children(swatches.into_iter().map(|(name, hue)| {
                        let on = match (prefs.glass_tint, hue) {
                            (None, None) => true,
                            (Some(a), Some(b)) => (a - b).abs() < 0.005,
                            _ => false,
                        };
                        let fill = match hue {
                            None => linear_gradient(135., linear_color_stop(hsla(0.76, 0.6, 0.45, 1.), 0.), linear_color_stop(hsla(0.6, 0.6, 0.45, 1.), 1.)),
                            Some(h) => linear_gradient(135., linear_color_stop(hsla(h, 0.65, 0.5, 1.), 0.), linear_color_stop(hsla((h + 0.05) % 1., 0.6, 0.4, 1.), 1.)),
                        };
                        div()
                            .id(SharedString::from(format!("tint-{name}")))
                            .size(px(22.))
                            .rounded_full()
                            .bg(fill)
                            .cursor_pointer()
                            .border_2()
                            .border_color(if on { th.foreground } else { transparent_black() })
                            .hover(|d| d.opacity(0.8))
                            .tooltip(tip(name))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.store.update(cx, |s, cx| s.set_prefs(|p| p.glass_tint = hue, cx));
                                if let Some(h) = hue {
                                    this.hue_slider.update(cx, |sl, cx| sl.set_value((h * 360.).round(), window, cx));
                                }
                                cx.notify();
                            }))
                    }))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(row("Custom"))
                    .child(div().flex_1().child(Slider::new(&self.hue_slider)))
                    .child(div().size(px(18.)).flex_none().rounded_full().bg(hsla(prefs.glass_tint.unwrap_or(0.83), 0.65, 0.5, 1.))),
            )
            .into_any_element()
    }

    fn settings_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let Some(st) = self.settings.as_ref() else { return div().into_any_element() };
        let (g_id, g_secret, m_id, poll_a, poll_i, ai_key, ai_model) = (st.g_id.clone(), st.g_secret.clone(), st.m_id.clone(), st.poll_a.clone(), st.poll_i.clone(), st.ai_key.clone(), st.ai_model.clone());
        let notifications = st.notifications;
        let prefs = self.store.read(cx).prefs;
        let accounts: Vec<(String, String)> = self.store.read(cx).accounts.iter().map(|a| (a.id.clone(), a.email.clone())).collect();

        let card = |title: &'static str, hint: Option<&'static str>| {
            div()
                .w_full()
                .p_4()
                .rounded_xl()
                .bg(th.background.opacity(0.7))
                .border_1()
                .border_color(th.border)
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                .when_some(hint, |d, h| d.child(div().text_xs().text_color(th.muted_foreground).child(h)))
        };
        let field = |label: &'static str, input: &Entity<InputState>| {
            div().flex().flex_col().gap_1().child(div().text_xs().text_color(th.muted_foreground).child(label)).child(Input::new(input))
        };
        type Act = fn(&mut MailView, &mut Context<MailView>);
        let seg = |id: &'static str, opts: Vec<(&'static str, bool, Act)>, cx: &mut Context<Self>| {
            let th = th.clone();
            div()
                .flex()
                .p(px(3.))
                .gap(px(3.))
                .rounded_lg()
                .bg(th.muted_foreground.opacity(0.12))
                .children(opts.into_iter().enumerate().map(|(i, (label, on, f))| {
                    let th = th.clone();
                    div()
                        .id(SharedString::from(format!("{id}-{i}")))
                        .flex_1()
                        .flex()
                        .justify_center()
                        .px_3()
                        .py(px(5.))
                        .rounded_md()
                        .text_sm()
                        .cursor_pointer()
                        .when(on, |d| d.bg(th.background).shadow_sm().font_weight(FontWeight::SEMIBOLD))
                        .when(!on, |d| d.text_color(th.muted_foreground).hover(|d| d.text_color(th.foreground)))
                        .active(|d| d.opacity(0.7))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            f(this, cx);
                            cx.notify();
                        }))
                }))
        };
        let toggle = |id: &'static str, label: &'static str, tipt: &'static str, on: bool, cx: &mut Context<Self>, f: fn(&mut Self, &mut Context<Self>)| {
            let th = th.clone();
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(th.list_active))
                .active(|d| d.opacity(0.7))
                .tooltip(tip(tipt))
                .child(glyph(if on { "check" } else { "circle" }, 14., if on { hsla(0.72, 0.8, 0.55, 1.) } else { th.muted_foreground }))
                .child(div().text_sm().child(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    f(this, cx);
                    cx.notify();
                }))
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(640.))
                    .px_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .child(Button::new("set-back").ghost().small().icon(ic("arrow-left")).label("Back").tooltip("Esc. Saves automatically").on_click(cx.listener(|this, _, window, cx| this.close_all(window, cx))))
                    .child(div().flex_1().text_center().font_weight(FontWeight::SEMIBOLD).child("Settings"))
                    .child(Button::new("set-save").primary().small().label("Save").tooltip("Applies right away, no restart").on_click(cx.listener(|this, _, window, cx| {
                        this.apply_settings(cx);
                        this.toast("Settings saved", cx);
                        this.close_all(window, cx);
                    }))),
            )
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.settings_smooth.handle)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        if this.settings_smooth.wheel(ev) {
                            cx.notify();
                        }
                    }))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .w_full()
                            .max_w(px(640.))
                            .px_4()
                            .pb_8()
                            .flex()
                            .flex_col()
                            .gap_3()
                            .child(
                                card("Accounts", None)
                                    .children(accounts.into_iter().map(|(id, email)| {
                                        let rid = id.clone();
                                        div()
                                            .flex()
                                            .items_center()
                                            .child(div().flex_1().text_sm().child(email))
                                            .child(Button::new(SharedString::from(format!("rm-{id}"))).ghost().small().label("Remove").tooltip("Signs out and deletes the local copy of this mailbox").on_click(cx.listener(move |this, _, _, cx| {
                                                this.store.read(cx).engine.clone().remove_account(&rid);
                                            })))
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .child(Button::new("set-gmail").small().icon(ic("plus")).label("Add Gmail").on_click(cx.listener(|this, _, window, cx| this.add_account(Provider::Gmail, window, cx))))
                                            .child(Button::new("set-outlook").small().icon(ic("plus")).label("Add Outlook").on_click(cx.listener(|this, _, window, cx| this.add_account(Provider::Outlook, window, cx)))),
                                    ),
                            )
                            .child(
                                card("Sign-in keys", Some("One time per PC. They let midmail ask Google / Microsoft to sign you in. They never leave this computer."))
                                    .child(field("Google client ID", &g_id))
                                    .child(field("Google client secret", &g_secret))
                                    .child(field("Microsoft client ID", &m_id))
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .child(Button::new("open-gcp").ghost().small().icon(ic("external-link")).label("Google Cloud").tooltip("Credentials page: create an OAuth client of type Desktop app").on_click(|_, _, cx| open_link("https://console.cloud.google.com/apis/credentials", cx)))
                                            .child(Button::new("open-entra").ghost().small().icon(ic("external-link")).label("Microsoft Entra").tooltip("App registrations: new registration, redirect http://localhost").on_click(|_, _, cx| open_link("https://entra.microsoft.com", cx))),
                                    ),
                            )
                            .child(
                                card("Updates", Some("midmail updates itself from GitHub. New builds install in the background."))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .child(div().flex_1().text_sm().child(match midmail_core::update::current_build() {
                                                0 => "Built on this PC".to_string(),
                                                n => format!("Build {n}"),
                                            }))
                                            .child(Button::new("upd-check").small().icon(ic("refresh-cw")).label("Check now").on_click(cx.listener(|this, _, _, cx| {
                                                let rx = this.store.read(cx).engine.update();
                                                this.toast("Checking for updates…", cx);
                                                cx.spawn(async move |this, cx| {
                                                    let r = rx.await.unwrap_or_else(|_| Err("cancelled".into()));
                                                    let _ = this.update(cx, |this, cx| match r {
                                                        Ok(Some(b)) => {
                                                            this.store.update(cx, |s, cx| {
                                                                s.update_ready = Some(b);
                                                                cx.notify();
                                                            });
                                                            this.toast(format!("Build {b} ready. Restart to use it"), cx);
                                                        }
                                                        Ok(None) => this.toast("You're on the latest build", cx),
                                                        Err(e) => this.toast_for(format!("Update check failed: {e}"), None, 5000, cx),
                                                    });
                                                })
                                                .detach();
                                            }))),
                                    ),
                            )
                            .child(
                                card("Sync", Some("How often midmail checks for new mail, in seconds."))
                                    .child(div().flex().gap_3().child(div().flex_1().child(field("While a window is open", &poll_a))).child(div().flex_1().child(field("In the background", &poll_i)))),
                            )
                            .child(
                                card("Appearance", None)
                                    .child(seg(
                                        "theme",
                                        vec![
                                            ("Match Windows", prefs.theme == ThemePref::System, |t, cx| t.store.update(cx, |s, cx| s.set_prefs(|p| p.theme = ThemePref::System, cx))),
                                            ("Light", prefs.theme == ThemePref::Light, |t, cx| t.store.update(cx, |s, cx| s.set_prefs(|p| p.theme = ThemePref::Light, cx))),
                                            ("Dark", prefs.theme == ThemePref::Dark, |t, cx| t.store.update(cx, |s, cx| s.set_prefs(|p| p.theme = ThemePref::Dark, cx))),
                                        ],
                                        cx,
                                    ))
                                    .child(toggle("t-glass", "Translucent glass", "See-through window with your desktop blurred behind it", prefs.glass, cx, |this, cx| {
                                        this.store.update(cx, |s, cx| s.set_prefs(|p| p.glass = !p.glass, cx))
                                    }))
                                    .when(prefs.glass, |d| d.child(self.glass_controls(cx))),
                            )
                            .child(
                                card("Notifications and widget", None)
                                    .child(toggle("t-notif", "Desktop notifications", "A ping for new mail from people and for codes", notifications, cx, |this, _| {
                                        if let Some(s) = this.settings.as_mut() {
                                            s.notifications = !s.notifications;
                                        }
                                    }))
                                    .child(toggle("t-desk", "Widget stays on the desktop", "Off: invisible until you push the mouse into the top-right corner", prefs.desktop_mode, cx, |this, cx| {
                                        this.store.update(cx, |s, cx| s.set_prefs(|p| p.desktop_mode = !p.desktop_mode, cx))
                                    }))
                                    .when(!prefs.desktop_mode, |d| {
                                        d.child(div().pt_1().text_xs().text_color(th.muted_foreground).child("Notch in the top-right corner"))
                                        .child(seg(
                                            "notch",
                                            vec![
                                                ("Always there", !prefs.notch_autohide, |t, cx| t.store.update(cx, |s, cx| s.set_prefs(|p| p.notch_autohide = false, cx))),
                                                ("Tucked away", prefs.notch_autohide, |t, cx| t.store.update(cx, |s, cx| s.set_prefs(|p| p.notch_autohide = true, cx))),
                                            ],
                                            cx,
                                        ))
                                        .child(div().pt_1().text_xs().text_color(th.muted_foreground).child("New codes and mail show as"))
                                        .child(seg(
                                            "alert",
                                            vec![
                                                ("Black notch", prefs.alert_style == AlertStyle::Notch, |t, cx| t.store.update(cx, |s, cx| s.set_prefs(|p| p.alert_style = AlertStyle::Notch, cx))),
                                                ("Sliding toast", prefs.alert_style == AlertStyle::Toast, |t, cx| t.store.update(cx, |s, cx| s.set_prefs(|p| p.alert_style = AlertStyle::Toast, cx))),
                                            ],
                                            cx,
                                        ))
                                    })
                                    .when(prefs.desktop_mode, |d| {
                                        d.child(toggle("t-keep", "Keep the widget expanded", "Never folds into the small pill", prefs.keep_expanded, cx, |this, cx| {
                                            this.store.update(cx, |s, cx| s.set_prefs(|p| p.keep_expanded = !p.keep_expanded, cx))
                                        }))
                                        .child(toggle("t-top", "Widget always on top", "Stays above other windows while on the desktop", prefs.desktop_on_top, cx, |this, cx| {
                                            this.store.update(cx, |s, cx| s.set_prefs(|p| p.desktop_on_top = !p.desktop_on_top, cx))
                                        }))
                                    }),
                            )
                            .child(
                                card("Signature", Some("Added to new messages and replies. One per account."))
                                    .child(div().flex().child(Button::new("set-sig").small().icon(ic("pen-line")).label("Edit signature").on_click(cx.listener(|this, _, window, cx| this.open_signature(window, cx))))),
                            )
                            .child(
                                card("AI helpers", Some("Summaries and draft replies. Get a key at console.anthropic.com."))
                                    .child(field("Anthropic API key", &ai_key))
                                    .child(field("Model", &ai_model)),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for MailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let glass = self.store.read(cx).prefs.glass;
        if self.glass_applied != Some(glass) {
            self.glass_applied = Some(glass);
            window.set_background_appearance(WindowBackgroundAppearance::Transparent);
            if glass {
                util::smooth_blur(window);
            }
        }
        let dark = cx.theme().is_dark();
        // glass lets the blurred desktop through
        let (clear, tint) = {
            let p = &self.store.read(cx).prefs;
            (p.glass_clear, p.glass_tint)
        };
        let alpha = if glass { 0.97 - 0.72 * clear.clamp(0., 1.) } else { 0.97 };
        let a = self.list_smooth.step();
        let b = self.reader_smooth.step();
        let c = self.settings_smooth.step();
        if a || b || c {
            window.request_animation_frame();
        }
        let th = cx.theme().clone();
        let no_accounts = self.store.read(cx).accounts.is_empty();

        let body: AnyElement = if self.settings.is_some() {
            self.settings_view(cx)
        } else if no_accounts {
            self.onboarding(cx)
        } else if self.compose.is_some() {
            self.compose_view(cx)
        } else if self.reading {
            self.reader(cx)
        } else {
            self.list(cx)
        };

        let key: SharedString = if self.settings.is_some() {
            "settings".into()
        } else if no_accounts {
            "onboarding".into()
        } else if self.compose.is_some() {
            "compose".into()
        } else if self.reading {
            format!("reader-{}", self.store.read(cx).selected.as_ref().map(|m| m.id.clone()).unwrap_or_default()).into()
        } else {
            let st = self.store.read(cx);
            format!("list-{:?}-{:?}", st.filter.view as u8, st.filter.account).into()
        };
        let rise = if self.reading || self.compose.is_some() { 14. } else { 6. };
        let body = div()
            .id(key.clone())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(body)
            .with_animation(key, glide(380), move |el, t| el.opacity(t).mt(px(rise * (1. - t))));
        let top = self.top_bar(cx);
        let menu = self.menu_open.then(|| self.menu(cx).into_any_element());
        let modal = self.snooze_for.is_some().then(|| self.snooze_modal(cx));
        let sig_modal = self.sig_edit.is_some().then(|| self.signature_modal(cx));
        let zones = (cx.has_active_drag() && !no_accounts && !self.reading && self.compose.is_none()).then(|| self.drop_zones(cx));
        let toast_act = self.toast_act;
        let row_menu = self.ctx_menu.is_some().then(|| self.row_menu(cx));
        let link_menu = self.link_menu.is_some().then(|| self.link_menu_view(cx));
        let lightbox = self.lightbox.is_some().then(|| self.lightbox_view(cx));
        let connecting = self.store.read(cx).connecting;
        let intro_view: Option<AnyElement> = if connecting || self.splash.is_some() {
            let st = self.store.read(cx);
            let mut cards: Vec<intro::CardSpec> = st
                .messages
                .iter()
                .chain(st.recent_unread.iter())
                .take(10)
                .map(|m| intro::CardSpec { name: m.sender_display().to_string(), subject: m.subject.clone(), hue: (m.from_addr.bytes().fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) % 360) as f32 / 360. })
                .collect();
            let mut i = 0;
            while cards.len() < 8 {
                cards.push(intro::CardSpec { name: String::new(), subject: String::new(), hue: [0.9, 0.72, 0.55, 0.08, 0.4, 0.62, 0.82][i % 7] });
                i += 1;
            }
            let size = window.bounds().size;
            let (w, h) = (f32::from(size.width), f32::from(size.height));
            let key = if connecting { "intro-connect".to_string() } else { format!("intro-{}", self.splash.unwrap_or(0)) };
            let title = connecting.then(|| ("Connecting your inbox".to_string(), "Finish signing in in your browser".to_string()));
            let sc = intro::scene(key, cards, w, h, connecting, title);
            Some(
                div()
                    .absolute()
                    .inset_0()
                    .child(sc)
                    .when(connecting, |d| {
                        d.child(div().absolute().bottom(px(40.)).w_full().flex().justify_center().child(Button::new("intro-cancel").ghost().small().label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |s, cx| {
                                s.connecting = false;
                                cx.notify();
                            });
                        }))))
                    })
                    .into_any_element(),
            )
        } else {
            None
        };
        let toast = self.toast.clone();
        div()
            .id("mail-root")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_all(window, cx);
                } else if ev.keystroke.key == "q" && ev.keystroke.modifiers.control {
                    cx.quit();
                }
            }))
            .size_full()
            .font_family(th.font_family.clone())
            .text_color(th.foreground)
            // the window is transparent; this rounded panel is the window
            .child(
                div()
                    .relative()
                    .size_full()
                    .map(|d| if glass { d.rounded(px(8.)) } else { d.rounded_2xl() })
                    .overflow_hidden()
                    .bg(if dark {
                        match tint { Some(h) => linear_gradient(135., linear_color_stop(hsla(h, 0.45, 0.12, alpha), 0.), linear_color_stop(hsla((h + 0.05) % 1., 0.4, 0.08, alpha), 1.)), None => linear_gradient(135., linear_color_stop(hsla(0.76, 0.35, 0.11, alpha), 0.), linear_color_stop(hsla(0.62, 0.35, 0.09, alpha), 1.)) }
                    } else {
                        match tint { Some(h) => linear_gradient(135., linear_color_stop(hsla(h, 0.8, 0.91, alpha), 0.), linear_color_stop(hsla((h + 0.05) % 1., 0.75, 0.9, alpha), 1.)), None => linear_gradient(135., linear_color_stop(hsla(0.72, 0.85, 0.90, alpha), 0.), linear_color_stop(hsla(0.56, 0.85, 0.91, alpha), 1.)) }
                    })
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .flex_col()

                            .bg(th.background.opacity(if glass { 0.28 } else { 0.55 }))
                            .child(top)
                            .child(body),
                    )
                    .child(img(util::grain_path()).absolute().inset_0().size_full().object_fit(ObjectFit::Cover))
                    .when_some(zones, |d, z| d.child(z))
                    .when_some(intro_view, |d, v| d.child(v))
                    .when_some(lightbox, |d, v| d.child(v))
                    .when_some(row_menu, |d, v| d.child(v))
                    .when_some(link_menu, |d, v| d.child(v))
                    .when_some(menu, |d, m| d.child(m))
                    .when_some(modal, |d, m| d.child(m))
                    .when_some(sig_modal, |d, m| d.child(m))
                    .when_some(toast, |d, t| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("toast-{t}")))
                                .absolute()
                                .bottom(px(32.))
                                .w_full()
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .px_4()
                                        .py_2()
                                        .rounded_full()
                                        .bg(th.background.opacity(0.97))
                                        .border_1()
                                        .border_color(th.border)
                                        .shadow_lg()
                                        .text_sm()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(t.clone())
                                        .when_some(toast_act, |d, act| {
                                            let ToastAct::Undo(qid) = act;
                                            d.child(Button::new("toast-undo").ghost().small().label("Undo").tooltip("Cancel sending and edit it again").on_click(cx.listener(move |this, _, window, cx| {
                                                let d = this.store.update(cx, |s, _| s.cancel_queued(qid));
                                                this.toast = None;
                                                this.toast_act = None;
                                                if let Some(d) = d {
                                                    this.reopen_draft(d, window, cx);
                                                }
                                                cx.notify();
                                            })))
                                        }),
                                )
                                .with_animation(SharedString::from(format!("toast-a-{t}")), glide(420), |el, k| el.opacity(k).mt(px(18. * (1. - k)))),
                        )
                    }),
            )
    }
}
