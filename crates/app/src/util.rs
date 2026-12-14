use chrono::{Datelike, Duration, Local, NaiveTime, TimeZone, Timelike, Weekday};

/// "14:05" today, "Dec 9" this year, "9 Dec 2025" otherwise.
pub fn short_time(ts: i64) -> String {
    let Some(dt) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let now = Local::now();
    if dt.date_naive() == now.date_naive() {
        dt.format("%H:%M").to_string()
    } else if dt.year() == now.year() {
        dt.format("%b %-d").to_string()
    } else {
        dt.format("%-d %b %Y").to_string()
    }
}

pub fn full_time(ts: i64) -> String {
    Local.timestamp_opt(ts, 0).single().map(|d| d.format("%a, %-d %b %Y  %H:%M").to_string()).unwrap_or_default()
}

pub fn age(secs: i64) -> String {
    let s = secs.max(0);
    if s < 60 {
        format!("{s}s ago")
    } else if s < 3600 {
        format!("{}m ago", s / 60)
    } else {
        format!("{}h ago", s / 3600)
    }
}

/// Open a file/folder in the OS file manager / default app.
pub fn open_path(p: &std::path::Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(p).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(p).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(p).spawn();
}

/// Fire-and-forget OS notification (own thread so a slow notification daemon never blocks the UI).
pub fn notify(title: String, body: String) {
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new().appname("midmail").summary(&title).body(&body).show();
    });
}

pub fn re_subject(s: &str) -> String {
    if s.trim_start().to_lowercase().starts_with("re:") { s.to_string() } else { format!("Re: {s}") }
}

pub fn quote(body: &str, from: &str, date: i64) -> String {
    let q: String = body.lines().take(60).map(|l| format!("> {l}\n")).collect();
    format!("\n\nOn {}, {} wrote:\n{}", full_time(date), from, q)
}

/// Snooze presets: (label, unix time). Pure function of `now` so it is testable.
pub fn snooze_presets(now: chrono::DateTime<Local>) -> Vec<(&'static str, String, i64)> {
    let at = |d: chrono::DateTime<Local>, h: u32| {
        Local
            .from_local_datetime(&d.date_naive().and_time(NaiveTime::from_hms_opt(h, 0, 0).unwrap()))
            .earliest()
            .unwrap_or(d)
    };
    let tomorrow = at(now + Duration::days(1), 8);
    let mut v = vec![("In 1 hour", "1h".to_string(), (now + Duration::hours(1)).timestamp())];
    // "Later today" only makes sense before ~7pm
    if now.hour() < 19 {
        let later = (now + Duration::hours(3)).min(at(now, 21));
        v.push(("Later today", later.format("%H:%M").to_string(), later.timestamp()));
    }
    v.push(("Tomorrow", "8:00".to_string(), tomorrow.timestamp()));
    // next Saturday 9:00 (skip if tomorrow already is the weekend)
    let mut d = now + Duration::days(1);
    while d.weekday() != Weekday::Sat {
        d += Duration::days(1);
    }
    let wk = at(d, 9);
    v.push(("This weekend", wk.format("%a").to_string(), wk.timestamp()));
    let mut d = now + Duration::days(1);
    while d.weekday() != Weekday::Mon {
        d += Duration::days(1);
    }
    let nx = at(d, 8);
    v.push(("Next week", nx.format("%a %-d %b").to_string(), nx.timestamp()));
    v
}

pub fn until_label(ts: i64) -> String {
    let Some(dt) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let now = Local::now();
    if dt.date_naive() == now.date_naive() {
        format!("today {}", dt.format("%H:%M"))
    } else if dt.date_naive() == (now + Duration::days(1)).date_naive() {
        format!("tomorrow {}", dt.format("%H:%M"))
    } else {
        dt.format("%a %-d %b").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_re() {
        assert_eq!(re_subject("hi"), "Re: hi");
        assert_eq!(re_subject("Re: hi"), "Re: hi");
        assert_eq!(re_subject("RE: hi"), "RE: hi");
    }

    #[test]
    fn ages() {
        assert_eq!(age(5), "5s ago");
        assert_eq!(age(125), "2m ago");
        assert_eq!(age(7300), "2h ago");
    }

    #[test]
    fn snooze_options() {
        let now = Local.with_ymd_and_hms(2026, 12, 10, 14, 30, 0).unwrap(); // Thursday
        let p = snooze_presets(now);
        let labels: Vec<_> = p.iter().map(|x| x.0).collect();
        assert_eq!(labels, ["In 1 hour", "Later today", "Tomorrow", "This weekend", "Next week"]);
        assert!(p.iter().all(|x| x.2 > now.timestamp()));
        let tomorrow = Local.timestamp_opt(p[2].2, 0).unwrap();
        assert_eq!((tomorrow.day(), tomorrow.hour()), (11, 8));
        let wk = Local.timestamp_opt(p[3].2, 0).unwrap();
        assert_eq!((wk.weekday(), wk.hour()), (Weekday::Sat, 9));
        let nx = Local.timestamp_opt(p[4].2, 0).unwrap();
        assert_eq!((nx.weekday(), nx.day()), (Weekday::Mon, 14));
        // late evening: no "Later today"
        let late = Local.with_ymd_and_hms(2026, 12, 10, 22, 0, 0).unwrap();
        assert!(!snooze_presets(late).iter().any(|x| x.0 == "Later today"));
    }
}

/// The app icon as a file on disk (the UI loads images by path).
pub fn app_icon_path() -> std::path::PathBuf {
    let p = midmail_core::paths::data_dir().join("brand").join("midmail.svg");
    if !p.is_file() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(&p, include_str!("../assets/midmail-icon.svg"));
    }
    p
}

/// The pink sticker, written to disk once so `img()` can load it.
#[allow(dead_code)]
pub fn sticker_path() -> std::path::PathBuf {
    let p = midmail_core::paths::data_dir().join("brand").join("midmail-sticker.svg");
    if !p.is_file() {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(&p, include_str!("../assets/midmail-sticker.svg"));
    }
    p
}

pub fn size_label(bytes: u64) -> String {
    match bytes {
        b if b >= 1_048_576 => format!("{:.1} MB", b as f64 / 1_048_576.0),
        b if b >= 1024 => format!("{} KB", b / 1024),
        b => format!("{b} B"),
    }
}

fn brand_file(name: &str, data: &[u8]) -> std::path::PathBuf {
    let p = midmail_core::paths::data_dir().join("brand").join(name);
    if std::fs::metadata(&p).map(|m| m.len() as usize != data.len()).unwrap_or(true) {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(&p, data);
    }
    p
}

/// "midmail" wordmark in dark ink + pink (for our light surfaces).
pub fn wordmark_path() -> std::path::PathBuf {
    brand_file("midmail-wordmark-dark.svg", include_bytes!("../assets/midmail-wordmark-dark.svg"))
}

/// Same wordmark with the original near-white "mid", for dark surfaces.
#[allow(dead_code)]
pub fn wordmark_light_path() -> std::path::PathBuf {
    brand_file("midmail-wordmark.svg", include_bytes!("../assets/midmail-wordmark.svg"))
}

/// midnite film grain (specks, ~3%), tiled out of couch's recipe.
pub fn grain_path() -> std::path::PathBuf {
    brand_file("grain.png", include_bytes!("../assets/grain.png"))
}

/// Is the mouse pushed into the primary screen's top-right corner? (the hot corner)
#[cfg(windows)]
pub fn cursor_in_corner() -> bool {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CXSCREEN};
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: plain Win32 queries writing into a local POINT
    unsafe {
        if GetCursorPos(&mut p) == 0 {
            return false;
        }
        let w = GetSystemMetrics(SM_CXSCREEN);
        p.x >= w - 4 && p.y <= 3
    }
}

#[cfg(not(windows))]
pub fn cursor_in_corner() -> bool {
    false
}


/// Floating widget windows: no Windows shadow or border, so nothing outlines the
/// see-through window (the faint "square" around the capsule / panel).
#[cfg(windows)]
pub fn clear_window_chrome(window: &gpui_kit::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_NCRENDERING_POLICY};
    let Ok(h) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(w) = h.as_raw() else { return };
    let hwnd = w.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    let disabled: u32 = 1; // DWMNCRP_DISABLED: no non-client shadow
    let none: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
    // SAFETY: valid HWND of our own window; pointers are to locals of the size passed
    unsafe {
        DwmSetWindowAttribute(hwnd, DWMWA_NCRENDERING_POLICY as u32, &disabled as *const u32 as *const _, 4);
        DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, &none as *const u32 as *const _, 4);
    }
}

#[cfg(not(windows))]
pub fn clear_window_chrome(_window: &gpui_kit::Window) {}

/// Glass without the lag. Windows' acrylic blur-behind (what GPUI's Blurred uses) stutters while
/// the mouse moves on Windows 10; the plain blur-behind accent is the same see-through blur,
/// drawn by DWM without that cost.
#[cfg(windows)]
pub fn smooth_blur(window: &gpui_kit::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        color: u32,
        anim: u32,
    }
    #[repr(C)]
    struct Data {
        attrib: u32,
        data: *mut core::ffi::c_void,
        size: usize,
    }
    let Ok(h) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(w) = h.as_raw() else { return };
    let hwnd = w.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    // SAFETY: looks up a documented-in-practice user32 export and calls it on our own window
    unsafe {
        let user32 = GetModuleHandleA(c"user32.dll".as_ptr() as *const u8);
        if user32.is_null() {
            return;
        }
        let Some(f) = GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr() as *const u8) else { return };
        let f: unsafe extern "system" fn(windows_sys::Win32::Foundation::HWND, *mut Data) -> i32 = std::mem::transmute(f);
        let mut accent = Accent { state: 3, flags: 0, color: 0, anim: 0 }; // ACCENT_ENABLE_BLURBEHIND
        let mut d = Data { attrib: 0x13, data: &mut accent as *mut Accent as *mut _, size: std::mem::size_of::<Accent>() };
        f(hwnd, &mut d);
    }
}

#[cfg(not(windows))]
pub fn smooth_blur(_window: &gpui_kit::Window) {}


/// The wordmark pre-rendered at 4x with proper anti-aliasing, so the small logo in the top bar
/// is drawn by smooth image scaling instead of a hard-edged vector raster.
pub fn wordmark_png(dark_ui: bool) -> std::path::PathBuf {
    if dark_ui {
        brand_file("midmail-wordmark@4x.png", include_bytes!("../assets/midmail-wordmark@4x.png"))
    } else {
        brand_file("midmail-wordmark-dark@4x.png", include_bytes!("../assets/midmail-wordmark-dark@4x.png"))
    }
}

pub fn glyph_png() -> std::path::PathBuf {
    brand_file("midmail-glyph@4x.png", include_bytes!("../assets/midmail-glyph@4x.png"))
}

/// Is Shift held right now (anywhere)? Used for the notch's Shift preview.
#[cfg(windows)]
pub fn shift_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
    // SAFETY: plain key-state query
    unsafe { (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
pub fn shift_held() -> bool {
    false
}

/// Several shapes in one window region (each a rounded rect; `glued` ones round only the
/// bottom-left corner because they sit in the screen's top-right corner).
#[cfg(windows)]
pub fn set_window_region_multi(window: &gpui_kit::Window, rects: &[(f32, f32, f32, f32, f32, bool)]) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Gdi::{CombineRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn, RGN_OR};
    let Ok(hh) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::Win32(wh) = hh.as_raw() else { return };
    let hwnd = wh.hwnd.get() as windows_sys::Win32::Foundation::HWND;
    let s = window.scale_factor();
    let px = |v: f32| (v * s).round() as i32;
    // SAFETY: our own window; SetWindowRgn takes ownership of the final region
    unsafe {
        let mut acc: windows_sys::Win32::Graphics::Gdi::HRGN = std::ptr::null_mut();
        for &(x, y, w, h, r, glued) in rects {
            let d = px(r * 2.).max(1);
            let rgn = if glued {
                CreateRoundRectRgn(px(x), px(y) - d, px(x + w) + d, px(y + h), d, d)
            } else {
                CreateRoundRectRgn(px(x), px(y), px(x + w) + 1, px(y + h) + 1, d, d)
            };
            if rgn.is_null() {
                continue;
            }
            if acc.is_null() {
                acc = rgn;
            } else {
                CombineRgn(acc, acc, rgn, RGN_OR);
                DeleteObject(rgn);
            }
        }
        if acc.is_null() {
            // nothing visible: keep a 1px sliver so the window stays alive
            acc = CreateRoundRectRgn(0, 0, 1, 1, 0, 0);
        }
        SetWindowRgn(hwnd, acc, 1);
    }
}

#[cfg(not(windows))]
pub fn set_window_region_multi(_window: &gpui_kit::Window, _rects: &[(f32, f32, f32, f32, f32, bool)]) {}
