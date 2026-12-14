//! The floating widget. Three shapes, one window at a time:
//!   Pill  – tiny unread indicator
//!   Toast – a new mail / code just arrived
//!   Card  – unread list, latest code, and the mode switches
//!
//! Floating mode: pinned top-right, above everything. Desktop mode: a normal widget on the desktop.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::*;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::Sizable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use midmail_core::prefs::Prefs;

use gpui_kit::component::Icon;
use crate::avatar;
use crate::store::{Alert, Store};
use crate::util;
use crate::smooth::Smooth;

pub const CARD_W: f32 = 344.0;
pub const CARD_H: f32 = 480.0;
const TOAST_SECS: u64 = 6;
const IDLE_SECS: u64 = 8;
const PURPLE: (f32, f32, f32) = (0.72, 0.8, 0.62);

/// the resting notch (WindyLand-style: flat top, rounded bottom, glued to the screen edge)
/// window height for the island: room for the Shift preview card under the mail pill
const ISLAND_H: f32 = COMPACT_H + PREVIEW_GAP + PREVIEW_H + 4.;
const COMPACT_W: f32 = 330.;
const COMPACT_H: f32 = 58.;
const PREVIEW_W: f32 = 300.;
const PREVIEW_H: f32 = 600.;
const PREVIEW_GAP: f32 = 10.;
const MINI_W: f32 = 128.;
const MINI_H: f32 = 28.;
/// distance from the screen's right edge, clear of a maximized window's – ▢ ✕
pub const NOTCH_RIGHT: f32 = 0.;
const NOTCH_R: f32 = 24.;
const PEEK_W: f32 = 184.;
const PEEK_H: f32 = 44.;
const PANEL_W: f32 = 372.;
const PANEL_H: f32 = 520.;
const NOTCH_W: f32 = 420.;
const SLIDE_W: f32 = 372.;
/// the fast-copy shortcut shown under codes
pub const HOTKEY: [&str; 3] = ["Ctrl", "Alt", "C"];

/// What the island ("Notch") is showing. Names used in chat:
/// Rest = "Notch", Hidden = "Tucked notch", Panel = "Notch panel",
/// Alert = "Code alert", Compact = "Mail pill", Preview = "Shift preview".
#[derive(Clone)]
enum Island {
    Hidden,
    Rest,
    Panel,
    Alert(Alert),
    Compact(midmail_core::Message),
    Preview(midmail_core::Message),
}

/// Critically-damped-ish springs (iOS-style): no fixed duration, it settles when it settles.
#[derive(Clone, Copy)]
struct Spring {
    x: [f32; 3],
    v: [f32; 3],
    to: [f32; 3],
    from: [f32; 3],
    /// stiffness and damping ratio (lower ratio = more bounce)
    k: f32,
    zeta: f32,
    last: Instant,
}

impl Spring {
    fn new(at: [f32; 3]) -> Self {
        Self { x: at, v: [0.; 3], to: at, from: at, k: 320., zeta: 0.74, last: Instant::now() }
    }
    fn go(&mut self, to: [f32; 3], bouncy: bool) {
        self.from = self.x;
        self.to = to;
        // opening: soft and a little bouncy (liquid); closing: firmer, no wobble
        (self.k, self.zeta) = if bouncy { (340., 0.9) } else { (420., 0.95) };
        self.last = Instant::now();
    }
    fn step(&mut self) {
        let mut dt = self.last.elapsed().as_secs_f32().min(1. / 20.);
        self.last = Instant::now();
        let c = 2. * self.zeta * self.k.sqrt();
        // a few sub-steps keep it stable at low frame rates
        while dt > 0. {
            let h = dt.min(1. / 240.);
            for i in 0..3 {
                let a = -self.k * (self.x[i] - self.to[i]) - c * self.v[i];
                self.v[i] += a * h;
                self.x[i] += self.v[i] * h;
            }
            dt -= h;
        }
    }
    fn settled(&self) -> bool {
        (0..3).all(|i| (self.x[i] - self.to[i]).abs() < 0.3 && self.v[i].abs() < 2.)
    }
    /// 0..1 how far along the current move is (by height, the most visible axis)
    fn progress(&self) -> f32 {
        let span = self.to[1] - self.from[1];
        if span.abs() < 1. {
            let wspan = self.to[0] - self.from[0];
            if wspan.abs() < 1. { 1. } else { ((self.x[0] - self.from[0]) / wspan).clamp(0., 1.) }
        } else {
            ((self.x[1] - self.from[1]) / span).clamp(0., 1.)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    // desktop mode
    Pill,
    Toast,
    Card,
    // floating mode (invisible until the top-right corner is touched)
    Hidden,
    /// always-there notch at the top edge
    Mini,
    Peek,
    Panel,
    Notch,
    Slide,
}

impl Shape {
    pub fn size(self) -> (f32, f32) {
        match self {
            Shape::Pill => (176., 52.),
            Shape::Toast => (380., 92.),
            Shape::Card => (CARD_W, CARD_H),
            Shape::Hidden => (1., 1.),
            // one window the island morphs inside; the window region follows the shape, so the
            // see-through rest never blocks clicks
            Shape::Mini => (NOTCH_W, ISLAND_H),
            Shape::Peek => (PEEK_W, PEEK_H),
            Shape::Panel => (PANEL_W, PANEL_H),
            Shape::Notch => (NOTCH_W, 178.),
            Shape::Slide => (SLIDE_W + 28., 196.),
        }
    }

    pub fn floating(self) -> bool {
        matches!(self, Shape::Hidden | Shape::Mini | Shape::Peek | Shape::Panel | Shape::Notch | Shape::Slide)
    }

    /// Floating shapes: distance of the window's top-right corner from the screen's top-right corner.
    /// Peek/Panel sit below the title-bar strip so they never cover a maximized window's ✕.
    pub fn inset(self) -> (f32, f32) {
        match self {
            Shape::Mini | Shape::Panel | Shape::Notch => (NOTCH_RIGHT, 0.),
            Shape::Slide => (0., 40.),
            _ => (10., 40.),
        }
    }
}

// floating palette (midnite: ink + pink)
fn ink() -> Hsla {
    black()
}
fn pink() -> Hsla {
    hsla(0.903, 1.0, 0.716, 1.)
}
fn fg() -> Hsla {
    hsla(0., 0., 1., 0.96)
}
fn dim() -> Hsla {
    hsla(0., 0., 1., 0.55)
}
fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
fn out_quint(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(5)
}
/// progress of a sub-step that runs from `a` to `b` of a longer animation
fn phase(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0., 1.)
}
fn lucide(name: &str, size: f32, color: Hsla) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(color)
}

/// Text that comes into focus: soft offset ghosts converge while the sharp copy fades in.
fn blur_in(text: String, p: f32, color: Hsla) -> Div {
    let k = 5. * (1. - p);
    let ghost = |dx: f32, dy: f32| div().absolute().left(px(dx)).top(px(dy)).w_full().truncate().opacity(0.22 * (1. - p)).child(text.clone());
    div()
        .relative()
        .w_full()
        .text_color(color)
        .child(ghost(-k, 0.))
        .child(ghost(k, 0.))
        .child(ghost(0., k * 0.6))
        .child(div().w_full().truncate().opacity(smooth(p)).child(text.clone()))
}

fn keycaps(color: Hsla, cap_bg: Hsla) -> Div {
    div().flex().items_center().gap_1().text_xs().text_color(color).children(HOTKEY.iter().map(|k| div().px(px(5.)).rounded(px(4.)).bg(cap_bg).child(*k))).child(div().ml_1().child("to copy"))
}

fn purple() -> Hsla {
    hsla(PURPLE.0, PURPLE.1, PURPLE.2, 1.)
}

fn glide(ms: u64) -> Animation {
    Animation::new(Duration::from_millis(ms)).with_easing(ease_out_quint())
}

pub struct WidgetView {
    store: Entity<Store>,
    open_main: Rc<dyn Fn(Option<String>, &mut App)>,
    /// asks the app to swap this window for another shape
    swap: Rc<dyn Fn(Shape, &mut App)>,
    shape: Shape,
    opened_with: Prefs,
    last_activity: Instant,
    seen_alert: u64,
    copied: Option<String>,
    /// floating: what this window was opened to show
    alert: Option<Alert>,
    born: Instant,
    copied_seq0: u64,
    away_since: Option<Instant>,
    /// fading out before the window closes
    leaving: bool,
    island: Island,
    spring: Spring,
    born_island: Instant,
    /// the detached Shift-preview card: 0 hidden .. 1 shown
    card: Spring,
    /// glide for the panel's mail list
    list_smooth: Smooth,
    _subs: Vec<Subscription>,
    _ticker: Task<()>,
    _float: Option<Task<()>>,
}

impl WidgetView {
    pub fn new(store: Entity<Store>, open_main: Rc<dyn Fn(Option<String>, &mut App)>, swap: Rc<dyn Fn(Shape, &mut App)>, shape: Shape, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (seen_alert, opened_with) = {
            let s = store.read(cx);
            (s.alert_seq, s.prefs)
        };
        let subs = vec![cx.observe(&store, |this, store, cx| {
            let (seq, prefs) = {
                let s = store.read(cx);
                (s.alert_seq, s.prefs)
            };
            let flags = |p: &Prefs| (p.desktop_mode, p.keep_expanded, p.desktop_on_top);
            if flags(&prefs) != flags(&this.opened_with) {
                // mode / pin / keep-open changed: reopen with the right window flags
                this.opened_with = prefs;
                let target = if !prefs.desktop_mode {
                    Shape::Mini
                } else if this.shape.floating() || (this.shape == Shape::Pill && prefs.keep_expanded) {
                    if prefs.keep_expanded { Shape::Card } else { Shape::Pill }
                } else {
                    this.shape
                };
                this.swap_to(target, true, cx);
            } else if seq != this.seen_alert && this.shape == Shape::Mini && prefs.alert_style == midmail_core::prefs::AlertStyle::Notch {
                this.seen_alert = seq;
                if !matches!(this.island, Island::Panel) {
                    let a = store.read(cx).last_alert.clone();
                    if let Some(a) = a {
                        this.copied_seq0 = store.read(cx).copied_seq;
                        this.born = Instant::now();
                        match a {
                            Alert::Mail(m) => this.set_island(Island::Compact(m)),
                            code => this.set_island(Island::Alert(code)),
                        }
                    }
                }
            } else if seq != this.seen_alert && prefs.desktop_mode && !this.shape.floating() {
                this.seen_alert = seq;
                this.last_activity = Instant::now();
                if this.shape == Shape::Pill {
                    this.swap_to(Shape::Toast, false, cx);
                }
            }
            cx.notify();
        })];
        let ticker = cx.spawn(async move |this, cx| {
            let mut n = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                n += 1;
                let alive = this
                    .update(cx, |this, cx| {
                        if n % 5 == 0 {
                            this.store.update(cx, |s, cx| s.reload(cx));
                        }
                        if this.shape.floating() {
                            return;
                        }
                        let folds = this.store.read(cx).prefs.folds();
                        let idle = this.last_activity.elapsed();
                        match this.shape {
                            Shape::Toast if idle > Duration::from_secs(TOAST_SECS) => {
                                this.swap_to(if folds { Shape::Pill } else { Shape::Card }, false, cx)
                            }
                            Shape::Card if folds && idle > Duration::from_secs(IDLE_SECS) => this.swap_to(Shape::Pill, false, cx),
                            Shape::Pill if !folds => this.swap_to(Shape::Card, false, cx),
                            _ => {}
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });
        let (alert, copied_seq0) = {
            let s = store.read(cx);
            (s.last_alert.clone(), s.copied_seq)
        };
        util::clear_window_chrome(window);
        // floating windows watch the cursor and fold away on their own
        let float = shape.floating().then(|| {
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_millis(45)).await;
                let ok = this.update_in(cx, |this, window, cx| this.float_tick(window, cx)).is_ok();
                if !ok {
                    break;
                }
            })
        });
        Self {
            store,
            open_main,
            swap,
            shape,
            opened_with,
            last_activity: Instant::now(),
            seen_alert,
            copied: None,
            alert,
            born: Instant::now(),
            copied_seq0,
            away_since: None,
            leaving: false,
            island: Island::Rest,
            spring: {
                let mut sp = Spring::new([MINI_W, 0., 12.]);
                sp.go([MINI_W, MINI_H, 12.], true);
                sp
            },
            card: Spring::new([0.; 3]),
            list_smooth: Smooth::new(ScrollHandle::new()),
            born_island: Instant::now(),
            _subs: subs,
            _ticker: ticker,
            _float: float,
        }
    }

    /// Window swaps happen outside this window's own update, so ask from a fresh task.
    fn swap_to(&mut self, shape: Shape, force: bool, cx: &mut Context<Self>) {
        if self.shape == shape && !force {
            return;
        }
        self.shape = shape;
        let cb = self.swap.clone();
        cx.spawn(async move |_, cx| {
            let _ = cx.update(|cx| cb(shape, cx));
        })
        .detach();
    }

    /// Play the exit (fade + lift) and then close the window.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.leaving {
            return;
        }
        self.leaving = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(260)).await;
            let _ = this.update(cx, |this, cx| {
                let rest = if this.store.read(cx).prefs.desktop_mode { Shape::Hidden } else { Shape::Mini };
                this.swap_to(rest, false, cx)
            });
        })
        .detach();
    }

    fn was_copied(&self, cx: &App) -> bool {
        self.store.read(cx).copied_seq > self.copied_seq0
    }

    fn island_size(&self, i: &Island) -> [f32; 3] {
        match i {
            Island::Hidden => [MINI_W * 0.5, 0., 8.],
            Island::Rest => [MINI_W, MINI_H, 12.],
            Island::Panel => [PANEL_W, PANEL_H, NOTCH_R],
            Island::Alert(a) => [NOTCH_W, if matches!(a, Alert::Code(_)) { 174. } else { 104. }, NOTCH_R],
            Island::Compact(_) | Island::Preview(_) => [COMPACT_W, COMPACT_H, 20.],
        }
    }

    fn resting(&self, cx: &App) -> Island {
        if self.store.read(cx).prefs.notch_autohide { Island::Hidden } else { Island::Rest }
    }

    fn set_island(&mut self, to: Island) {
        let bouncy = !matches!(to, Island::Rest | Island::Hidden);
        let size = self.island_size(&to);
        self.card.go([if matches!(to, Island::Preview(_)) { 1. } else { 0. }, 0., 0.], true);
        self.island = to;
        self.born_island = Instant::now();
        if matches!(self.island, Island::Panel) {
            self.list_smooth.reset();
        }
        self.spring.go(size, bouncy);
        self.away_since = None;
    }

    fn float_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let age = self.born.elapsed();
        if self.shape == Shape::Mini {
            let hovered = window.is_window_hovered();
            let corner = util::cursor_in_corner();
            let shift = util::shift_held();
            let since_move = self.spring.last.elapsed();
            let _ = since_move;
            match self.island.clone() {
                Island::Hidden => {
                    // tucked away: only the very corner wakes it
                    if corner {
                        self.set_island(Island::Panel);
                    }
                }
                Island::Rest => {
                    if hovered || corner {
                        if self.away_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(90) {
                            self.set_island(Island::Panel);
                        }
                    } else {
                        self.away_since = None;
                    }
                }
                Island::Panel => {
                    if hovered || corner || self.born_island.elapsed() < Duration::from_millis(500) {
                        self.away_since = None;
                    } else if self.away_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(320) {
                        let r = self.resting(cx);
                        self.set_island(r);
                    }
                }
                Island::Alert(a) => {
                    let is_code = matches!(a, Alert::Code(_));
                    if self.was_copied(cx) {
                        if self.away_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(1400) {
                            let r = self.resting(cx);
                            self.set_island(r);
                        }
                    } else if hovered {
                        self.born = Instant::now() - Duration::from_secs(2);
                    } else if age > Duration::from_secs(if is_code { 14 } else { 8 }) {
                        let r = self.resting(cx);
                        self.set_island(r);
                    }
                }
                Island::Compact(m) => {
                    if shift {
                        self.set_island(Island::Preview(m));
                    } else if hovered {
                        self.born = Instant::now() - Duration::from_secs(2);
                    } else if age > Duration::from_secs(8) {
                        let r = self.resting(cx);
                        self.set_island(r);
                    }
                }
                Island::Preview(m) => {
                    if !shift {
                        self.born = Instant::now() - Duration::from_secs(3);
                        self.set_island(Island::Compact(m));
                    }
                }
            }
            cx.notify();
            return;
        }
        let here = window.is_window_hovered() || util::cursor_in_corner();
        match self.shape {
            Shape::Mini => {
                if window.is_window_hovered() {
                    if self.away_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(110) {
                        self.swap_to(Shape::Panel, false, cx);
                    }
                } else {
                    self.away_since = None;
                }
                return;
            }
            Shape::Peek | Shape::Panel => {
                let grace = Duration::from_millis(if self.shape == Shape::Peek { 650 } else { 380 });
                if here || age < Duration::from_millis(500) {
                    self.away_since = None;
                } else if self.away_since.get_or_insert_with(Instant::now).elapsed() > grace {
                    self.leave(cx);
                }
            }
            Shape::Notch | Shape::Slide => {
                let is_code = matches!(self.alert, Some(Alert::Code(_)));
                if self.was_copied(cx) {
                    if self.away_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(1400) {
                        self.leave(cx);
                    }
                } else if window.is_window_hovered() {
                    self.born = Instant::now() - Duration::from_secs(2);
                } else if age > Duration::from_secs(if is_code { 14 } else { 8 }) {
                    self.leave(cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    fn touch(&mut self) {
        self.last_activity = Instant::now();
    }

    // ---------------- Pill ----------------
    fn pill(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let unread = self.store.read(cx).unread_total;
        let label = if unread == 0 { "Inbox zero".to_string() } else { format!("{unread} unread") };
        let dot = div().size(px(8.)).rounded_full().bg(if unread > 0 { purple() } else { th.muted_foreground.opacity(0.4) });
        div()
            .id("w-pill")
            .size_full()
            .child(
                div()
                    .id("w-pill-body")
                    .size_full()
                    .rounded_full()
                    .bg(th.background.opacity(0.92))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(th.foreground)
                    .active(|d| d.opacity(0.75))
                    .child(img(util::wordmark_path()).w(px(56.)).flex_none())
                    .child(if unread > 0 {
                        dot.with_animation("pulse", Animation::new(Duration::from_millis(1800)).repeat().with_easing(pulsating_between(0.35, 1.0)), |el, o| el.opacity(o)).into_any_element()
                    } else {
                        dot.into_any_element()
                    })
                    .child(label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.touch();
                        this.swap_to(Shape::Card, false, cx);
                    })),
            )
            .with_animation("pill-in", glide(360), |el, t| el.opacity(t))
            .into_any_element()
    }

    // ---------------- Toast ----------------
    fn toast(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let alert = self.store.read(cx).last_alert.clone();
        let open = self.open_main.clone();
        let body: AnyElement = match alert {
            Some(Alert::Mail(m)) => {
                let id = m.id.clone();
                div()
                    .id("toast-mail")
                    .size_full()
                    .px_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .active(|d| d.opacity(0.8))
                    .child(avatar::avatar(&m, 38., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(m.sender_display().to_string()))
                            .child(div().text_sm().truncate().child(m.subject.clone()))
                            .child(div().text_xs().text_color(th.muted_foreground).truncate().child(m.snippet.clone())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        open(Some(id.clone()), cx);
                        this.swap_to(Shape::Pill, false, cx);
                    }))
                    .into_any_element()
            }
            Some(Alert::Code(o)) => {
                let code = o.code.clone();
                let is_copied = self.copied.as_deref() == Some(o.code.as_str());
                div()
                    .size_full()
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .child(div().text_xs().text_color(th.muted_foreground).child(format!("{} code", o.issuer)))
                            .child(div().text_2xl().font_weight(FontWeight::BOLD).font_family("Consolas").child(o.code.clone())),
                    )
                    .child(Button::new("t-copy").primary().small().label(if is_copied { "Copied" } else { "Copy" }).on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                        this.copied = Some(code.clone());
                        this.touch();
                        cx.notify();
                    })))
                    .into_any_element()
            }
            None => div().into_any_element(),
        };
        div()
            .id("w-toast")
            .size_full()
            .on_mouse_move(cx.listener(|this, _, _, _| this.touch()))
            .child(
                div()
                    .size_full()
                    .relative()
                    .rounded_2xl()
                    .overflow_hidden()
                    .bg(th.background.opacity(0.94))
                    .child(body)
                    .child(
                        div()
                            .id("toast-x")
                            .absolute()
                            .top(px(6.))
                            .right(px(10.))
                            .text_color(th.muted_foreground)
                            .cursor_pointer()
                            .active(|d| d.opacity(0.6))
                            .child("×")
                            .on_click(cx.listener(|this, _, _, cx| this.swap_to(Shape::Pill, false, cx))),
                    ),
            )
            .with_animation("toast-in", glide(480), |el, t| el.opacity(t).mt(px(-22. * (1. - t))))
            .into_any_element()
    }

    // ---------------- switches ----------------
    fn switch(&self, id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>, f: fn(&mut Prefs)) -> impl IntoElement {
        let th = cx.theme().clone();
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .active(|d| d.opacity(0.7))
            .child(
                div()
                    .relative()
                    .w(px(30.))
                    .h(px(18.))
                    .rounded_full()
                    .bg(if on { purple() } else { th.muted_foreground.opacity(0.3) })
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}-knob-{on}")))
                            .absolute()
                            .top(px(2.))
                            .size(px(14.))
                            .rounded_full()
                            .bg(white())
                            .left(px(if on { 14. } else { 2. }))
                            .with_animation(SharedString::from(format!("{id}-k-{on}")), glide(240), move |el, t| el.left(px(if on { 2. + 12. * t } else { 14. - 12. * t }))),
                    ),
            )
            .child(div().text_xs().child(label))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.touch();
                this.store.update(cx, |s, cx| s.set_prefs(f, cx));
            }))
    }

    fn mode_picker(&self, desktop: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let th = cx.theme().clone();
        let seg = |id: &'static str, label: &'static str, active: bool, cx: &mut Context<Self>, set_desktop: bool| {
            let th = th.clone();
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_full()
                .text_xs()
                .cursor_pointer()
                .active(|d| d.opacity(0.7))
                .when(active, |d| d.bg(th.background).font_weight(FontWeight::SEMIBOLD))
                .when(!active, |d| d.text_color(th.muted_foreground))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.touch();
                    this.store.update(cx, |s, cx| s.set_prefs(|p| p.desktop_mode = set_desktop, cx));
                }))
        };
        div()
            .flex()
            .p(px(2.))
            .rounded_full()
            .bg(th.muted_foreground.opacity(0.14))
            .child(seg("m-float", "Floating", !desktop, cx, false))
            .child(seg("m-desk", "Desktop", desktop, cx, true))
    }

    // ---------------- Card ----------------
    fn card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let th = cx.theme().clone();
        let st = self.store.read(cx);
        let unread = st.unread_total;
        let otp = st.otps.first().cloned();
        let recent = st.recent_unread.clone();
        let prefs = st.prefs;
        let now = midmail_core::now();
        let copied = self.copied.clone();
        let no_accounts = st.accounts.is_empty();
        let open = self.open_main.clone();
        let open2 = self.open_main.clone();
        let draggable = prefs.desktop_mode;

        let list: AnyElement = if no_accounts {
            div().p_4().text_sm().text_color(th.muted_foreground).child("Open midmail to add an account.").into_any_element()
        } else if recent.is_empty() {
            div().p_4().flex().flex_col().items_center().gap_2().text_sm().text_color(th.muted_foreground).child(img(util::wordmark_path()).w(px(120.))).child("Inbox zero").into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .children(recent.into_iter().map(|m| {
                    let id = m.id.clone();
                    let open = open2.clone();
                    let th2 = th.clone();
                    div()
                        .id(SharedString::from(format!("w-{}", m.id)))
                        .px_2()
                        .py_2()
                        .rounded_lg()
                        .cursor_pointer()
                        .active(|d| d.opacity(0.7))
                        .hover(|d| d.bg(th2.list_active))
                        .flex()
                        .gap_3()
                        .items_center()
                        .child(avatar::avatar(&m, 30., cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(m.sender_display().to_string()))
                                        .child(div().text_xs().text_color(th2.muted_foreground).child(util::short_time(m.date))),
                                )
                                .child(div().text_sm().truncate().child(m.subject.clone())),
                        )
                        .on_click(move |_, _, cx| open(Some(id.clone()), cx))
                }))
                .into_any_element()
        };

        div()
            .id("w-card")
            .size_full()
            .on_mouse_move(cx.listener(|this, _, _, _| this.touch()))
            .child(
                div()
                    .size_full()
                    .rounded_2xl()
                    .overflow_hidden()
                    .bg(th.background.opacity(0.94))
                    .text_color(th.foreground)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .when(draggable, |d| d.window_control_area(WindowControlArea::Drag))
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_4()
                            .pt_3()
                            .pb_2()
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap_2()
                                    .child(div().text_2xl().font_weight(FontWeight::BOLD).child(unread.to_string()))
                                    .child(div().text_sm().text_color(th.muted_foreground).child("unread")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .child(Button::new("w-refresh").ghost().small().icon(Icon::empty().path("icons/refresh-cw.svg")).on_click(cx.listener(|this, _, _, cx| this.store.read(cx).engine.refresh())))
                                    .child(Button::new("w-open").ghost().small().label("Open").on_click(move |_, _, cx| open(None, cx))),
                            ),
                    )
                    .when_some(otp, |d, o| {
                        let code = o.code.clone();
                        let is_copied = copied.as_deref() == Some(o.code.as_str());
                        d.child(
                            div()
                                .mx_3()
                                .mb_2()
                                .p_3()
                                .rounded_xl()
                                .bg(purple().opacity(0.14))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .child(div().text_xs().text_color(th.muted_foreground).child(format!("{} · {}", o.issuer, util::age(now - o.received))))
                                        .child(div().text_2xl().font_weight(FontWeight::BOLD).font_family("Consolas").child(o.code.clone())),
                                )
                                .child(Button::new("w-copy").primary().small().label(if is_copied { "Copied" } else { "Copy" }).on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                                    this.copied = Some(code.clone());
                                    cx.notify();
                                }))),
                        )
                    })
                    .child(div().id("w-list").flex_1().overflow_y_scroll().px_2().pb_2().child(list))
                    // footer: where does the widget live?
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .border_t_1()
                            .border_color(th.border.opacity(0.5))
                            .child(self.mode_picker(prefs.desktop_mode, cx))
                            .when(prefs.desktop_mode, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .gap_4()
                                        .child(self.switch("sw-keep", "Keep expanded", prefs.keep_expanded, cx, |p| p.keep_expanded = !p.keep_expanded))
                                        .child(self.switch("sw-top", "Always on top", prefs.desktop_on_top, cx, |p| p.desktop_on_top = !p.desktop_on_top)),
                                )
                            })
                            .when(!prefs.desktop_mode, |d| d.child(div().text_xs().text_color(th.muted_foreground).child("Pinned top-right above everything"))),
                    ),
            )
            .with_animation("card-in", glide(420), |el, t| el.opacity(t).mt(px(10. * (1. - t))))
            .into_any_element()
    }
}


impl WidgetView {
    // ---------------- floating: the island ----------------
    fn island_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.spring.step();
        self.card.step();
        let [w, h, r] = self.spring.x;
        let (w, h, r) = (w.max(0.), h.max(0.), r.max(0.));
        let p = self.spring.progress();
        let opening = !matches!(self.island, Island::Rest | Island::Hidden);
        let card = self.card.x[0].clamp(0., 1.2);
        let gliding = self.list_smooth.step();
        if !self.spring.settled() || !self.card.settled() || gliding {
            window.request_animation_frame();
        }
        // clicks outside the black shapes reach whatever is underneath
        let mut rects = vec![(NOTCH_W - w, 0., w, h + 1., r, true)];
        if card > 0.02 {
            let ch = PREVIEW_H * card.min(1.);
            rects.push((NOTCH_W - PREVIEW_W, COMPACT_H + PREVIEW_GAP, PREVIEW_W, ch, 22., false));
        }
        util::set_window_region_multi(window, &rects);

        // content fades in only once the shape has mostly arrived (no clipped, half-drawn text)
        let reveal = if opening { smooth((p - 0.55) / 0.4) } else { 0. };
        let content: AnyElement = match self.island.clone() {
            Island::Hidden => div().into_any_element(),
            Island::Rest => {
                let o = smooth((p - 0.5) / 0.5);
                self.mini_content(cx).opacity(o).into_any_element()
            }
            Island::Panel if reveal <= 0.001 => div().into_any_element(),
            Island::Panel => div().absolute().top_0().right_0().w(px(PANEL_W)).h(px(PANEL_H)).opacity(reveal).mt(px(10. * (1. - reveal))).child(self.panel(cx)).into_any_element(),
            Island::Alert(_) => div().absolute().top_0().right_0().w(px(NOTCH_W)).h(px(PANEL_H)).opacity(reveal).child(self.alert_view(true, cx)).into_any_element(),
            Island::Compact(m) | Island::Preview(m) => self.mail_pill(&m, cx).opacity(reveal.max(if matches!(self.island, Island::Preview(_)) { 1. } else { 0. })).into_any_element(),
        };
        let preview = match &self.island {
            Island::Preview(m) => Some(m.clone()),
            _ => None,
        };
        // soft top highlight + hairline edge: the "liquid glass" sheen on black
        let sheen = linear_gradient(180., linear_color_stop(hsla(0., 0., 1., 0.07), 0.), linear_color_stop(hsla(0., 0., 1., 0.0), 0.35));
        div()
            .id("w-island")
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .w(px(w))
                    .h(px(h))
                    .rounded_bl(px(r))
                    .overflow_hidden()
                    .bg(ink())
                    .child(div().absolute().inset_0().bg(sheen))
                    .child(content),
            )
            .when(card > 0.02, |d| {
                let m = preview.clone();
                let c = card.min(1.);
                d.child(
                    div()
                        .absolute()
                        .top(px(COMPACT_H + PREVIEW_GAP - 14. * (1. - c)))
                        .right_0()
                        .w(px(PREVIEW_W))
                        .h(px(PREVIEW_H * c))
                        .rounded(px(22.))
                        .overflow_hidden()
                        .bg(ink())
                        .border_1()
                        .border_color(hsla(0., 0., 1., 0.08))
                        .opacity(smooth(c / 0.5))
                        .when_some(m, |d, m| d.child(self.preview_card(&m, cx))),
                )
            })
            .into_any_element()
    }

    /// "Mail pill": sender icon where the M sits, the subject scrolling, the Shift hint under it.
    fn mail_pill(&mut self, m: &midmail_core::Message, cx: &mut Context<Self>) -> Stateful<Div> {
        let subject = m.subject.clone();
        let sender = m.sender_display().to_string();
        let avail = COMPACT_W - 80.;
        let est = subject.chars().count() as f32 * 7.2;
        let overflow = (est - avail).max(0.);
        let id = m.id.clone();
        let open = self.open_main.clone();
        div()
            .id("w-pill")
            .absolute()
            .top_0()
            .right_0()
            .w(px(COMPACT_W))
            .h(px(COMPACT_H))
            .pl_4()
            .pr_4()
            .flex()
            .items_center()
            .gap_3()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                open(Some(id.clone()), cx);
                let r = this.resting(cx);
                this.set_island(r);
                cx.notify();
            }))
            .child(avatar::avatar(m, 30., cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(fg())
                            .child({
                                let inner = div().flex().child(subject.clone());
                                if overflow > 0. {
                                    // marquee: hold, glide to the end, hold, back
                                    inner
                                        .with_animation("pill-marquee", Animation::new(Duration::from_millis(((overflow / 28.) * 1000.) as u64 + 3200)).repeat(), move |el, t| {
                                            let k = if t < 0.2 { 0. } else if t < 0.8 { smooth((t - 0.2) / 0.6) } else { 1. };
                                            el.ml(px(-overflow * k))
                                        })
                                        .into_any_element()
                                } else {
                                    inner.into_any_element()
                                }
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_xs()
                            .text_color(dim())
                            .child(div().truncate().max_w(px(120.)).child(sender))
                            .child("·")
                            .child("hold")
                            .child(div().px(px(5.)).rounded(px(4.)).bg(hsla(0., 0., 1., 0.12)).text_color(fg()).child("Shift"))
                            .child("for more"),
                    ),
            )
    }

    /// "Shift preview": the mail on a tall detached card under the pill.
    fn preview_card(&mut self, m: &midmail_core::Message, cx: &mut Context<Self>) -> AnyElement {
        let body = if m.body.trim().is_empty() { m.snippet.clone() } else { midmail_core::html::plain(&midmail_core::html::readable(&m.body)) };
        let body: String = body.chars().take(2400).collect();
        div()
            .size_full()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .text_color(fg())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(avatar::avatar(m, 32., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().child(m.sender_display().to_string()))
                            .child(div().text_xs().text_color(dim()).child(util::short_time(m.date))),
                    ),
            )
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).line_height(relative(1.25)).child(m.subject.clone()))
            .child(div().h(px(1.)).bg(hsla(0., 0., 1., 0.08)))
            .child(div().flex_1().min_h_0().overflow_hidden().text_sm().line_height(relative(1.6)).text_color(hsla(0., 0., 1., 0.82)).child(body))
            .child(div().text_xs().text_color(dim()).child("Let go of Shift to close · click the pill to open"))
            .into_any_element()
    }

    fn mini_content(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let st = self.store.read(cx);
        let unread = st.unread_total;
        let has_code = !st.otps.is_empty();
        div()
            .id("w-mini")
            .absolute()
            .top_0()
            .right_0()
            .w(px(MINI_W))
            .h(px(MINI_H))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.set_island(Island::Panel);
                cx.notify();
            }))
            .child(img(util::glyph_png()).w(px(16.)).h(px(12.)).flex_none())
            .child(div().flex_1())
            .when(has_code, |d| d.child(lucide("key-round", 12., pink())))
            .when(unread > 0, |d| {
                d.child(div().size(px(6.)).rounded_full().bg(pink()).with_animation("mini-dot", Animation::new(Duration::from_millis(1600)).repeat().with_easing(pulsating_between(0.4, 1.0)), |el, o| el.opacity(o)))
                    .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(fg()).child(unread.to_string()))
            })
    }

    // ---------------- floating: Peek ----------------
    /// Touch the top-right corner: a dark capsule grows out of it with the unread count.
    fn peek(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let unread = self.store.read(cx).unread_total;
        let has_code = !self.store.read(cx).otps.is_empty();
        let label = match unread {
            0 => "inbox zero".to_string(),
            n => format!("{n} new"),
        };
        let dot = div().size(px(8.)).rounded_full().bg(if unread > 0 { pink() } else { dim() });
        let content = div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(PEEK_W))
            .h(px(PEEK_H))
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg())
            .child(if unread > 0 {
                dot.with_animation("pk-dot", Animation::new(Duration::from_millis(1600)).repeat().with_easing(pulsating_between(0.35, 1.0)), |el, o| el.opacity(o)).into_any_element()
            } else {
                dot.into_any_element()
            })
            .child(div().flex_1().child(label))
            .when(has_code, |d| d.child(lucide("key-round", 14., pink())))
            .child(lucide("chevron-down", 14., dim()));
        div()
            .id("w-peek")
            .size_full()
            .flex()
            .justify_end()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.swap_to(Shape::Panel, false, cx)))
            .child(
                div()
                    .relative()
                    .h(px(PEEK_H))
                    .rounded_full()
                    .overflow_hidden()
                    .bg(ink())
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.08))
                    .child(content)
                    .with_animation("peek-in", Animation::new(Duration::from_millis(520)), |el, t| {
                        let e = out_quint(t);
                        el.w(px(PEEK_H + (PEEK_W - PEEK_H) * e)).mt(px(-PEEK_H * 0.7 * (1. - e))).opacity(smooth(t / 0.4))
                    }),
            )
            .into_any_element()
    }

    // ---------------- floating: Panel ----------------
    /// Click the capsule: it opens into the full panel, recent mail with unread on top.
    fn panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let st = self.store.read(cx);
        let unread = st.unread_total;
        let otp = st.otps.first().cloned();
        let recent = st.recent.clone();
        let no_accounts = st.accounts.is_empty();
        let now = midmail_core::now();
        let copied = self.was_copied(cx);
        let open = self.open_main.clone();
        let open_rows = self.open_main.clone();
        let _leaving = self.leaving;

        let rows: Vec<AnyElement> = recent
            .into_iter()
            .enumerate()
            .map(|(i, m)| {
                let id = m.id.clone();
                let open = open_rows.clone();
                let unread = m.unread;
                div()
                    .id(SharedString::from(format!("pn-{}", m.id)))
                    .px_2()
                    .py(px(7.))
                    .rounded_lg()
                    .cursor_pointer()
                    .hover(|d| d.bg(hsla(0., 0., 1., 0.07)))
                    .active(|d| d.opacity(0.7))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().size(px(6.)).flex_none().rounded_full().when(unread, |d| d.bg(pink())))
                    .child(avatar::avatar(&m, 30., cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .gap_2()
                                    .child(div().text_sm().truncate().text_color(fg()).font_weight(if unread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).child(m.sender_display().to_string()))
                                    .child(div().flex_none().text_xs().text_color(dim()).child(util::short_time(m.date))),
                            )
                            .child(div().text_sm().truncate().text_color(if unread { fg() } else { dim() }).child(m.subject.clone())),
                    )
                    .on_click(move |_, _, cx| open(Some(id.clone()), cx))
                    .with_animation(SharedString::from(format!("pn-in-{i}")), Animation::new(Duration::from_millis(380 + 35 * i as u64)), move |el, t| {
                        let start = (0.08 * i as f32).min(0.6);
                        let p = out_quint(phase(t, start, 1.));
                        el.opacity(p).mt(px(10. * (1. - p)))
                    })
                    .into_any_element()
            })
            .collect();

        let body = div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(PANEL_W))
            .h(px(PANEL_H))
            .flex()
            .flex_col()
            .text_color(fg())
            .child(
                div()
                    .px_4()
                    .pt_4()
                    .pb_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(div().text_2xl().font_weight(FontWeight::BOLD).child(unread.to_string()))
                            .child(div().text_sm().text_color(dim()).child(if unread == 1 { "unread" } else { "unread" })),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(Button::new("pn-refresh").ghost().small().icon(Icon::empty().path("icons/refresh-cw.svg")).tooltip("Check now").on_click(cx.listener(|this, _, _, cx| this.store.read(cx).engine.refresh())))
                            .child(Button::new("pn-open").ghost().small().icon(Icon::empty().path("icons/external-link.svg")).tooltip("Open midmail").on_click(move |_, _, cx| open(None, cx))),
                    ),
            )
            .when_some(otp, |d, o| {
                let age = util::age(now - o.received);
                d.child(
                    div()
                        .mx_3()
                        .mb_2()
                        .p_3()
                        .rounded_xl()
                        .bg(pink().opacity(0.14))
                        .border_1()
                        .border_color(pink().opacity(0.25))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(div().text_xs().text_color(dim()).child(format!("{} · {}", o.issuer, age)))
                                .child(div().text_2xl().font_weight(FontWeight::BOLD).font_family("Consolas").child(o.code.clone()))
                                .child(keycaps(dim(), hsla(0., 0., 1., 0.1))),
                        )
                        .child(self.copy_button("pn-copy", copied, true, cx)),
                )
            })
            .child(
                div()
                    .id("pn-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_smooth.handle)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                        if this.list_smooth.wheel(ev) {
                            window.request_animation_frame();
                            cx.notify();
                        }
                    }))
                    .px_2()
                    .pb_3()
                    .when(no_accounts, |d| d.child(div().p_4().text_sm().text_color(dim()).child("Open midmail to add an account.")))
                    .when(!no_accounts && rows.is_empty(), |d| d.child(div().p_6().flex().justify_center().text_sm().text_color(dim()).child("Inbox zero")))
                    .children(rows),
            );

        div().id("w-panel").size_full().relative().child(body).into_any_element()
    }

    fn copy_button(&self, id: &'static str, copied: bool, dark: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, col) = if dark { (hsla(0., 0., 1., 0.12), fg()) } else { (hsla(0.78, 0.3, 0.2, 0.08), hsla(0.78, 0.3, 0.15, 1.)) };
        div()
            .id(id)
            .size(px(38.))
            .flex_none()
            .rounded_full()
            .bg(if copied { pink() } else { bg })
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|d| d.opacity(0.85))
            .active(|d| d.opacity(0.6))
            .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Copy code").build(window, cx))
            .child(lucide(if copied { "check" } else { "copy" }, 16., if copied { white() } else { col }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.store.update(cx, |s, cx| s.copy_latest_code(cx));
            }))
    }

    // ---------------- floating: alerts ----------------
    /// `notch`: black shape melting out of the screen's top-right edge. Otherwise: light card sliding in.
    fn alert_view(&mut self, notch: bool, cx: &mut Context<Self>) -> AnyElement {
        let copied = self.was_copied(cx);
        let alert = self.alert.clone();
        let (sender, subject, summary, code, open_id, avatar_el): (String, String, String, Option<String>, Option<String>, Option<AnyElement>) = match &alert {
            Some(Alert::Code(o)) => {
                let m = self.store.read(cx).db.get_message(&o.msg_id).ok().flatten();
                let sender = m.as_ref().map(|m| m.sender_display().to_string()).unwrap_or_else(|| o.issuer.clone());
                let summary = m.as_ref().map(|m| m.snippet.clone()).unwrap_or_default();
                let av = m.as_ref().map(|m| avatar::avatar(m, 30., cx).into_any_element());
                (sender, o.subject.clone(), summary, Some(o.code.clone()), Some(o.msg_id.clone()), av)
            }
            Some(Alert::Mail(m)) => (m.sender_display().to_string(), m.subject.clone(), m.snippet.clone(), None, Some(m.id.clone()), Some(avatar::avatar(m, 30., cx).into_any_element())),
            None => (String::new(), String::new(), String::new(), None, None, None),
        };
        let has_code = code.is_some();
        let has_avatar = avatar_el.is_some();
        let (w, h) = (if notch { NOTCH_W } else { SLIDE_W }, if has_code { 174. } else { 104. });
        let code_w = code.as_ref().map(|c| c.chars().count() as f32 * 18.).unwrap_or(0.);
        let (txt, sub, cap) = if notch { (fg(), dim(), hsla(0., 0., 1., 0.12)) } else { (hsla(0.78, 0.3, 0.12, 1.), hsla(0.78, 0.1, 0.42, 1.), hsla(0.78, 0.3, 0.2, 0.08)) };
        let copy_btn = self.copy_button("al-copy", copied, notch, cx).into_any_element();
        let open = self.open_main.clone();
        let leaving = self.leaving;
        let _ = leaving;

        let text_col = move |t: f32| {
            let p1 = out_quint(phase(t, 0.28, 0.55));
            let p2 = phase(t, 0.5, 0.95);
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .opacity(p1)
                .mt(px(6. * (1. - p1)))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().text_color(txt).child(sender.clone()))
                .child(div().text_sm().truncate().text_color(txt).child(subject.clone()))
                .when(!summary.is_empty(), |d| d.child(blur_in(summary.clone(), p2, sub).text_xs()))
        };

        let content = move |t: f32| {
            let p_code = out_quint(phase(t, 0.42, 0.75));
            div()
                .absolute()
                .top_0()
                .right_0()
                .w(px(w))
                .h(px(h))
                .pl_5()
                .pr_4()
                .py_4()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .items_start()
                        .when(has_avatar, |d| d.child(div().size(px(30.)).flex_none()))
                        .child(text_col(t)),
                )
                .when_some(code.clone(), |d, c| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .opacity(p_code)
                            .mt(px(8. * (1. - p_code)))
                            .child(div().h(px(36.)).flex().items_center().text_3xl().font_weight(FontWeight::BOLD).font_family("Consolas").text_color(if notch { white() } else { txt }).child(c))
                            .child(keycaps(sub, cap)),
                    )
                })
        };

        // avatar + copy button are real elements; they ride on top of the animated text column
        let overlay = div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(w))
            .h(px(h))
            .pl_5()
            .pr_4()
            .py_4()
            .child(div().children(avatar_el))
            // copy icon sits right after the code, on its line
            .when(has_code, |d| d.child(div().absolute().left(px(20. + code_w + 12.)).bottom(px(16. + 18. + 6. - 1.)).child(copy_btn)));

        let clickable = div()
            .id("al-body")
            .absolute()
            .inset_0()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(id) = &open_id {
                    open(Some(id.clone()), cx);
                }
                if this.shape == Shape::Mini {
                    let r = this.resting(cx);
                    this.set_island(r);
                    cx.notify();
                } else {
                    this.leave(cx);
                }
            }));

        if notch {
            div()
                .id("w-notch")
                .absolute()
                .top_0()
                .right_0()
                .w(px(w))
                .h(px(h))
                .child(div().absolute().inset_0().with_animation("notch-content", Animation::new(Duration::from_millis(1200)), move |el, t| el.child(content(t))))
                .child(clickable)
                .child(div().absolute().inset_0().child(overlay).with_animation("notch-ov", Animation::new(Duration::from_millis(1200)), |el, t| el.opacity(out_quint(phase(t, 0.3, 0.6)))))
                .into_any_element()
        } else {
            div()
                .id("w-slide")
                .size_full()
                .relative()
                .overflow_hidden()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .w(px(w))
                        .h(px(h))
                        .rounded_2xl()
                        .overflow_hidden()
                        .bg(white().opacity(0.96))
                        .border_1()
                        .border_color(hsla(0., 0., 0., 0.07))
                        .shadow_lg()
                        .child(div().absolute().inset_0().with_animation("slide-c", Animation::new(Duration::from_millis(1300)), move |el, t| el.child(content(t))))
                        .child(overlay)
                        .child(clickable)
                        .with_animation("slide-in", Animation::new(Duration::from_millis(620)), move |el, t| {
                            let e = out_quint(t);
                            el.right(px(14. - (w + 30.) * (1. - e)))
                        }),
                )
                .into_any_element()
        }
    }
}

impl Render for WidgetView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let el = match self.shape {
            Shape::Pill => self.pill(cx),
            Shape::Toast => self.toast(cx),
            Shape::Card => self.card(cx),
            Shape::Hidden => div().into_any_element(),
            Shape::Mini => self.island_view(window, cx),
            Shape::Peek => self.peek(cx),
            Shape::Panel => self.panel(cx),
            Shape::Notch | Shape::Slide => self.alert_view(self.shape == Shape::Notch, cx),
        };
        if self.leaving && self.shape != Shape::Panel && self.shape != Shape::Notch {
            let up = if self.shape == Shape::Slide { 0. } else { -10. };
            let right = if self.shape == Shape::Slide { 40. } else { 0. };
            return div()
                .size_full()
                .child(el)
                .with_animation("leave", Animation::new(Duration::from_millis(220)).with_easing(ease_in_out), move |d, t| d.opacity(1. - t).mt(px(up * t)).ml(px(right * t)))
                .into_any_element();
        }
        el
    }
}
