//! Smooth wheel scrolling. GPUI jumps a whole wheel notch at once; we let it, then rewind and
//! glide to where it wanted to go. Touchpads (precise deltas) are left alone, they're smooth already.

use std::time::Instant;

use gpui_kit::*;

pub struct Smooth {
    pub handle: ScrollHandle,
    shown: f32,
    target: f32,
    active: bool,
    last: Instant,
}

impl Smooth {
    pub fn new(handle: ScrollHandle) -> Self {
        Self { handle, shown: 0., target: 0., active: false, last: Instant::now() }
    }

    fn set(&self, y: f32) {
        let x = self.handle.offset().x;
        self.handle.set_offset(point(x, px(y)));
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.shown = 0.;
        self.target = 0.;
        self.set(0.);
    }

    /// Hook on an ancestor of the scrolling element (runs after the element scrolled itself).
    pub fn wheel(&mut self, ev: &ScrollEvent) -> bool {
        let now_y = f32::from(self.handle.offset().y);
        if ev.delta.precise() {
            self.active = false;
            self.shown = now_y;
            self.target = now_y;
            return false;
        }
        let delta = now_y - self.shown;
        let min = -f32::from(self.handle.max_offset().y);
        let base = if self.active { self.target } else { self.shown };
        self.target = (base + delta).clamp(min.min(0.), 0.);
        self.set(self.shown);
        if !self.active {
            self.last = Instant::now();
        }
        self.active = true;
        true
    }

    /// Call every frame; true while still gliding.
    pub fn step(&mut self) -> bool {
        if !self.active {
            self.shown = f32::from(self.handle.offset().y);
            return false;
        }
        let dt = self.last.elapsed().as_secs_f32().clamp(0.001, 0.05);
        self.last = Instant::now();
        let k = 1. - (-dt * 14.).exp();
        self.shown += (self.target - self.shown) * k;
        if (self.target - self.shown).abs() < 0.5 {
            self.shown = self.target;
            self.active = false;
        }
        self.set(self.shown);
        self.active
    }
}
