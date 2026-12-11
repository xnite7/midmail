//! The intro: recent mails float around the icon, then get pulled in. Used while starting up and
//! while an account is connecting. Pure motion math lives here so it can be tested.

use std::f32::consts::TAU;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::util;

const CW: f32 = 236.;
const CH: f32 = 54.;

#[derive(Clone)]
pub struct CardSpec {
    pub name: String,
    pub subject: String,
    pub hue: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub opacity: f32,
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * t
}

/// Where card `i` of `n` is at life `u` (0..1): first it drifts in and floats, then spirals into the middle.
pub fn pose(i: usize, n: usize, u: f32, clock: f32) -> Pose {
    let a = (i as f32 / n.max(1) as f32) * TAU + (i % 2) as f32 * 0.35 + 0.3;
    let ring = 270. + (i % 3) as f32 * 46.;
    if u < 0.4 {
        let k = u / 0.4;
        let bob = (clock * TAU * 0.8 + i as f32 * 1.7).sin() * 7.;
        Pose { x: ring * a.cos(), y: ring * 0.6 * a.sin() + bob, scale: 0.88 + 0.12 * smooth(k / 0.5), opacity: smooth(k / 0.2) }
    } else {
        let s = (u - 0.4) / 0.6;
        let e = ease_in(s);
        let ang = a + 2.2 * e;
        let r = ring * (1. - e);
        Pose { x: r * ang.cos(), y: r * 0.6 * ang.sin(), scale: 1. - 0.88 * e, opacity: 1. - smooth((s - 0.7) / 0.3) }
    }
}

/// How hard the icon "gulps": 1 right as a card lands, fading quickly.
pub fn bump(us: &[f32]) -> f32 {
    us.iter().map(|u| (-((1. - u) / 0.07).powi(2)).exp() * if *u > 0.5 { 1. } else { 0. }).fold(0., f32::max)
}

/// Life of every card for a one-shot intro at progress `t` (0..1).
pub fn once_lives(n: usize, t: f32) -> Vec<f32> {
    (0..n).map(|i| ((t - i as f32 / n.max(1) as f32 * 0.25) / 0.75).clamp(0., 1.)).collect()
}

/// Life of every card for an endless stream at progress `t`.
pub fn loop_lives(n: usize, t: f32) -> Vec<f32> {
    (0..n).map(|i| (t + i as f32 / n.max(1) as f32).fract()).collect()
}

fn card(c: &CardSpec, p: Pose, cx0: f32, cy0: f32) -> impl IntoElement {
    let sc = p.scale;
    let big = sc > 0.8;
    let ink = hsla(0.75, 0.2, 0.15, 1.);
    let soft = hsla(0.75, 0.1, 0.55, 1.);
    let bar = move |w: f32, col: Hsla| div().h(px(7. * sc)).w(px(w * sc)).rounded_full().bg(col.opacity(0.35));
    let initial = c.name.chars().next().map(|x| x.to_uppercase().to_string()).unwrap_or_default();
    div()
        .absolute()
        .left(px(cx0 + p.x - CW * sc / 2.))
        .top(px(cy0 + p.y - CH * sc / 2.))
        .w(px(CW * sc))
        .h(px(CH * sc))
        .px(px(10. * sc))
        .rounded(px(16. * sc))
        .bg(white().opacity(0.9))
        .border_1()
        .border_color(hsla(0., 0., 0., 0.06))
        .opacity(p.opacity)
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(10. * sc))
        .child(
            div()
                .size(px(30. * sc))
                .flex_none()
                .rounded_full()
                .bg(hsla(c.hue, 0.7, 0.62, 1.))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(white())
                .when(big, |d| d.child(initial.clone())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5. * sc))
                .when(big && !c.name.is_empty(), |d| d.child(div().truncate().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(ink).child(c.name.clone())))
                .when(!big || c.name.is_empty(), |d| d.child(bar(90., ink)))
                .when(big && !c.subject.is_empty(), |d| d.child(div().truncate().text_xs().text_color(soft).child(c.subject.clone())))
                .when(!big || c.subject.is_empty(), |d| d.child(bar(140., soft))),
        )
}

/// Full-window intro. `looping` = endless stream (connecting); otherwise one pass that fades out.
pub fn scene(key: String, cards: Vec<CardSpec>, w: f32, h: f32, looping: bool, title: Option<(String, String)>) -> AnyElement {
    let (cx0, cy0) = (w / 2., h / 2. - 20.);
    let n = cards.len();
    let dur = if looping { Duration::from_millis(3600) } else { Duration::from_millis(2900) };
    let anim = Animation::new(dur);
    let anim = if looping { anim.repeat() } else { anim };
    div()
        .id(SharedString::from(key.clone()))
        .absolute()
        .inset_0()
        .overflow_hidden()
        .bg(linear_gradient(135., linear_color_stop(hsla(0.74, 0.7, 0.96, 1.), 0.), linear_color_stop(hsla(0.58, 0.8, 0.96, 1.), 1.)))
        .occlude()
        .with_animation(SharedString::from(key), anim, move |el, t| {
            let us = if looping { loop_lives(n, t) } else { once_lives(n, t) };
            let g = bump(&us);
            let fade = if looping { 1. } else { 1. - smooth((t - 0.9) / 0.1) };
            let icon = 88. * (1. + 0.18 * g);
            let ring = |d: f32, a: f32| div().absolute().left(px(cx0 - d / 2.)).top(px(cy0 - d / 2.)).size(px(d)).rounded_full().bg(hsla(0.9, 0.9, 0.72, a));
            let mut el = el
                .opacity(fade)
                .child(ring(300. + 40. * g, 0.05 + 0.05 * g))
                .child(ring(220. + 30. * g, 0.07 + 0.08 * g))
                .child(ring(150. + 20. * g, 0.10 + 0.14 * g));
            for (i, c) in cards.iter().enumerate() {
                el = el.child(card(c, pose(i, n, us[i], t), cx0, cy0));
            }
            el = el.child(img(util::app_icon_path()).absolute().left(px(cx0 - icon / 2.)).top(px(cy0 - icon / 2.)).size(px(icon)));
            if let Some((a, b)) = &title {
                el = el.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(cy0 + 96.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).text_color(hsla(0.75, 0.2, 0.15, 1.)).child(a.clone()))
                        .child(div().text_sm().text_color(hsla(0.75, 0.1, 0.45, 1.)).child(b.clone())),
                );
            }
            el
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn cards_end_at_the_icon() {
        let p = pose(2, 8, 1.0, 0.0);
        assert!(p.x.abs() < 1. && p.y.abs() < 1.);
        assert!(p.opacity < 0.01);
        assert!(pose(2, 8, 0.2, 0.0).opacity > 0. && pose(2, 8, 0.0, 0.0).opacity == 0.);
    }

    #[::core::prelude::v1::test]
    fn lives_progress() {
        let l = once_lives(4, 1.0);
        assert!(l.iter().all(|u| (*u - 1.).abs() < 1e-3));
        assert!(once_lives(4, 0.0).iter().all(|u| *u == 0.));
        assert!(bump(&[1.0]) > 0.99 && bump(&[0.3]) == 0.);
    }
}
