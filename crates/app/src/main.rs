// Release builds on Windows are GUI apps (no console window).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod avatar;
mod crashlog;
mod intro;
mod smooth;
mod thumb;
mod store;
mod ui_main;
mod ui_widget;
mod util;

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;
use midmail_core::{paths, Config, Db, Engine};

use store::Store;
use ui_main::MailView;
use ui_widget::{Shape, WidgetView};

/// Handles to the live windows so the widget can raise / reopen the main one.
#[derive(Default)]
struct Windows {
    main: Option<(AnyWindowHandle, Entity<MailView>)>,
    widget: Option<AnyWindowHandle>,
    widget_shape: Option<Shape>,
}

fn open_main(store: &Entity<Store>, wins: &Rc<RefCell<Windows>>, select: Option<String>, cx: &mut App) {
    // existing window: raise + optionally select
    let existing = wins.borrow().main.clone();
    if let Some((handle, view)) = existing {
        let ok = handle
            .update(cx, |_, window, cx| {
                window.activate_window();
                if let Some(id) = &select {
                    view.update(cx, |v, cx| v.select_message(id, window, cx));
                }
            })
            .is_ok();
        if ok {
            return;
        }
    }
    // (re)create
    let store = store.clone();
    let wins2 = wins.clone();
    let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        window_min_size: Some(size(px(860.), px(520.))),
        // frameless + transparent: the rounded glass panel is drawn by the app
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let task = open_clear(opts, cx, move |window, cx| {
        cx.new(|cx| MailView::new(store.clone(), window, cx))
    });
    cx.spawn(async move |cx| {
        if let Ok((handle, view)) = task.await {
            wins2.borrow_mut().main = Some((handle, view.clone()));
            if let Some(id) = select {
                let _ = handle.update(cx, |_, window, cx| view.update(cx, |v, cx| v.select_message(&id, window, cx)));
            }
        }
    })
    .detach();
}

fn open_widget(store: &Entity<Store>, wins: &Rc<RefCell<Windows>>, cx: &mut App) {
    let p = store.read(cx).prefs;
    if !p.desktop_mode {
        // floating: the small black notch at the top edge
        open_widget_at(store, wins, Shape::Mini, None, None, cx);
        return;
    }
    let shape = if p.keep_expanded { Shape::Card } else { Shape::Pill };
    open_widget_at(store, wins, shape, None, None, cx);
}

/// Swap the widget for another shape / mode. The new window opens at the same top-right corner first,
/// then the old one closes, so there is never a moment without a widget.
fn swap_widget(store: &Entity<Store>, wins: &Rc<RefCell<Windows>>, shape: Shape, cx: &mut App) {
    let desktop = store.read(cx).prefs.desktop_mode;
    let old = wins.borrow().widget;
    if shape == Shape::Hidden {
        let mut w = wins.borrow_mut();
        w.widget = None;
        w.widget_shape = None;
        drop(w);
        if let Some(old) = old {
            let _ = old.update(cx, |_, window, _| window.remove_window());
        }
        return;
    }
    // floating mode is always pinned top-right; desktop mode remembers where you dragged it
    let anchor = if desktop && !shape.floating() {
        old.and_then(|h| h.update(cx, |_, w, _| {
            let b = w.bounds();
            point(b.right(), b.top())
        }).ok())
    } else {
        None
    };
    open_widget_at(store, wins, shape, anchor, old, cx);
}

fn open_widget_at(
    store: &Entity<Store>,
    wins: &Rc<RefCell<Windows>>,
    shape: Shape,
    anchor: Option<Point<Pixels>>,
    close_after: Option<AnyWindowHandle>,
    cx: &mut App,
) {
    let prefs = store.read(cx).prefs;
    let (w, h) = shape.size();
    let screen = cx.primary_display().map(|d| d.bounds());
    let right_top = if shape.floating() {
        let (dx, dy) = shape.inset();
        screen.map(|b| point(b.right() - px(dx), b.top() + px(dy))).unwrap_or_else(|| point(px(100. + w), px(dy)))
    } else {
        anchor
            .or_else(|| screen.map(|b| point(b.right() - px(20.), b.top() + px(48.))))
            .unwrap_or_else(|| point(px(100. + w), px(100.)))
    };
    let origin = point(right_top.x - px(w), right_top.y);
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size: size(px(w), px(h)) })),
        titlebar: None,
        focus: false,
        kind: if shape.floating() || prefs.on_top() { WindowKind::PopUp } else { WindowKind::Normal },
        is_resizable: false,
        is_minimizable: false,
        // we draw our own rounded shape, so the window itself is fully transparent
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("midmail-widget".into()),
        ..Default::default()
    };
    let (store_a, wins_a) = (store.clone(), wins.clone());
    let (store_b, wins_b) = (store.clone(), wins.clone());
    let task = open_clear(opts, cx, move |window, cx| {
        let open: Rc<dyn Fn(Option<String>, &mut App)> = Rc::new(move |select, cx| open_main(&store_a, &wins_a, select, cx));
        let (s2, w2) = (store_b.clone(), wins_b.clone());
        let swap: Rc<dyn Fn(Shape, &mut App)> = Rc::new(move |sh, cx| swap_widget(&s2, &w2, sh, cx));
        let store_c = store_b.clone();
        cx.new(|cx| WidgetView::new(store_c, open, swap, shape, window, cx))
    });
    let wins_c = wins.clone();
    cx.spawn(async move |cx| {
        if let Ok((handle, _)) = task.await {
            {
                let mut w = wins_c.borrow_mut();
                w.widget = Some(handle.into());
                w.widget_shape = Some(shape);
            }
            if let Some(old) = close_after {
                let _ = old.update(cx, |_, window, _| window.remove_window());
            }
        }
    })
    .detach();
}

/// System tray icon: left click opens midmail, right click shows Open / Quit.
#[cfg(windows)]
fn setup_tray(store: &Entity<Store>, wins: &Rc<RefCell<Windows>>, cx: &mut App) {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let open_item = MenuItem::new("Open midmail", true, None);
    let quit_item = MenuItem::new("Quit midmail", true, None);
    let menu = Menu::new();
    if menu.append_items(&[&open_item, &quit_item]).is_err() {
        return;
    }
    let mut b = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false).with_tooltip("midmail");
    // the .ico embedded by build.rs (resource id 1)
    if let Ok(icon) = tray_icon::Icon::from_resource(1, Some((32, 32))) {
        b = b.with_icon(icon);
    }
    let Ok(tray) = b.build() else { return };
    // lives as long as the app
    std::mem::forget(tray);

    let (open_id, quit_id) = (open_item.id().clone(), quit_item.id().clone());
    std::mem::forget(open_item);
    std::mem::forget(quit_item);
    let (store, wins) = (store.clone(), wins.clone());
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
        let mut open = false;
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == quit_id {
                let _ = cx.update(|cx| cx.quit());
            } else if ev.id == open_id {
                open = true;
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                open = true;
            }
        }
        if open {
            let _ = cx.update(|cx| open_main(&store, &wins, None, cx));
        }
    })
    .detach();
}

/// Floating mode plumbing: hot corner -> Peek, new code/mail -> Notch or Slide, Ctrl+Alt+C -> copy code.
fn setup_floating(store: &Entity<Store>, wins: &Rc<RefCell<Windows>>, cx: &mut App) {
    // alerts
    let (s1, w1) = (store.clone(), wins.clone());
    let mut seen = store.read(cx).alert_seq;
    cx.observe(store, move |st, cx| {
        let (seq, prefs) = {
            let s = st.read(cx);
            (s.alert_seq, s.prefs)
        };
        if seq == seen {
            return;
        }
        seen = seq;
        if prefs.desktop_mode || w1.borrow().widget_shape == Some(Shape::Panel) {
            return;
        }
        // the island morphs into the alert itself
        if prefs.alert_style == midmail_core::prefs::AlertStyle::Notch && w1.borrow().widget_shape == Some(Shape::Mini) {
            return;
        }
        let shape = match prefs.alert_style {
            midmail_core::prefs::AlertStyle::Notch => Shape::Notch,
            midmail_core::prefs::AlertStyle::Toast => Shape::Slide,
        };
        let (s, w) = (s1.clone(), w1.clone());
        // swap outside the observer callback
        cx.defer(move |cx| swap_widget(&s, &w, shape, cx));
    })
    .detach();

    // hot corner (+ global copy shortcut on Windows)
    #[cfg(windows)]
    let hotkey = {
        use global_hotkey::hotkey::{Code, HotKey, Modifiers};
        let hk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyC);
        let id = hk.id();
        match global_hotkey::GlobalHotKeyManager::new() {
            Ok(m) => {
                let ok = m.register(hk).is_ok();
                std::mem::forget(m);
                ok.then_some(id)
            }
            Err(_) => None,
        }
    };
    let (store, wins) = (store.clone(), wins.clone());
    cx.spawn(async move |cx| {
        let mut dwell = 0u32;
        loop {
            cx.background_executor().timer(std::time::Duration::from_millis(60)).await;
            #[cfg(windows)]
            if let Some(id) = hotkey {
                while let Ok(ev) = global_hotkey::GlobalHotKeyEvent::receiver().try_recv() {
                    if ev.id == id && ev.state == global_hotkey::HotKeyState::Pressed {
                        let _ = store.update(cx, |s, cx| s.copy_latest_code(cx));
                    }
                }
            }
            let floating = cx.update(|cx| !store.read(cx).prefs.desktop_mode);
            let idle = wins.borrow().widget_shape.is_none();
            // floating mode always shows the resting notch (e.g. after switching modes)
            if floating && idle {
                dwell += 1;
                if dwell == 2 {
                    let _ = cx.update(|cx| swap_widget(&store, &wins, Shape::Mini, cx));
                }
            } else {
                dwell = 0;
            }
        }
    })
    .detach();
}


/// Start the new build and quit this one.
pub fn restart(show_window: bool, cx: &mut App) {
    if let Ok(exe) = std::env::current_exe() {
        let mut c = std::process::Command::new(exe);
        c.arg("--updated");
        if !show_window {
            c.arg("--background");
        }
        if c.spawn().is_ok() {
            cx.quit();
        }
    }
}

/// Updates install themselves: check GitHub shortly after start and then every 20 minutes. Once a
/// new build is downloaded we switch to it at the first quiet moment: the main window closed or
/// in the background, and no email being written. It restarts quietly into the tray/notch.
fn setup_updates(store: &Entity<Store>, wins: &Rc<RefCell<Windows>>, cx: &mut App) {
    let (store, wins) = (store.clone(), wins.clone());
    cx.spawn(async move |cx| {
        let mut wait = std::time::Duration::from_secs(15);
        loop {
            cx.background_executor().timer(wait).await;
            wait = std::time::Duration::from_secs(20 * 60);
            if cx.update(|cx| store.read(cx).update_ready.is_none()) {
                let rx = cx.update(|cx| store.read(cx).engine.update());
                if let Ok(Ok(Some(build))) = rx.await {
                    cx.update(|cx| {
                        store.update(cx, |s, cx| {
                            s.update_ready = Some(build);
                            cx.notify();
                        })
                    });
                }
            }
            if cx.update(|cx| store.read(cx).update_ready.is_none()) {
                continue;
            }
            // downloaded: wait for a quiet moment, checking every 20 seconds
            loop {
                let applied = cx.update(|cx| {
                    let main = wins.borrow().main.clone();
                    match main {
                        None => {
                            restart(false, cx);
                            true
                        }
                        Some((h, view)) => {
                            let writing = view.read(cx).busy();
                            let in_front = h.update(cx, |_, window, _| window.is_window_active()).unwrap_or(false);
                            if !writing && !in_front {
                                // quietly: never pop a window up over whatever you're doing
                                restart(false, cx);
                                true
                            } else {
                                false
                            }
                        }
                    }
                });
                if applied {
                    return;
                }
                cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
            }
        }
    })
    .detach();
}

/// Like `gpui_kit::open_window`, but the root surface stays see-through: the kit's Root paints the
/// theme background over the whole window, which turned the floating widget into a white box.
fn open_clear<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<anyhow::Result<(AnyWindowHandle, Entity<V>)>> {
    let built = Rc::new(RefCell::new(None));
    let window = cx.open_window(options, {
        let built = built.clone();
        move |window, cx| {
            let view = build(window, cx);
            *built.borrow_mut() = Some(view.clone());
            cx.new(|cx| gpui_kit::base::Root::new(view, window, cx).bg(transparent_black()))
        }
    });
    cx.spawn(async move |_| {
        let window = window.await?;
        let view = built.borrow_mut().take().ok_or_else(|| anyhow::anyhow!("window build closure did not run"))?;
        Ok((window.into(), view))
    })
}

/// Light/dark from the setting (System follows Windows).
pub fn apply_theme(pref: midmail_core::prefs::ThemePref, cx: &mut App) {
    use midmail_core::prefs::ThemePref;
    let dark = match pref {
        ThemePref::Dark => true,
        ThemePref::Light => false,
        ThemePref::System => matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    };
    let want = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    if Theme::global(cx).is_dark() != dark {
        Theme::change(want, None, cx);
        Theme::global_mut(cx).font_family = "Inter".into();
        cx.refresh_windows();
    }
}

fn main() {
    crashlog::install();
    // Single instance: a second launch would double-poll your mail, so it just exits.
    // After a self-update the old process is still closing; give it a few seconds.
    let updated = std::env::args().any(|a| a == "--updated");
    let mut tries = if updated { 40 } else { 1 };
    let _single = loop {
        match std::net::TcpListener::bind("127.0.0.1:47213") {
            Ok(l) => break l,
            Err(_) if tries > 1 => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Err(_) => return,
        }
    };
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        midmail_core::update::cleanup(&dir);
    }
    // `--background` (used by autostart): only the widget opens, the main window waits for you.
    let background = std::env::args().any(|a| a == "--background");

    let cfg = Config::load();
    let db = match Db::open(&paths::db_path()) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("cannot open database: {e:#}");
            std::process::exit(1);
        }
    };
    let (engine, events) = Engine::start(db, cfg.clone()).expect("engine failed to start");

    gpui_kit::application().with_assets(AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        // Inter, bundled so it looks the same on every PC
        let _ = cx.text_system().add_fonts(vec![
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.otf").as_slice()),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.otf").as_slice()),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.otf").as_slice()),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Bold.otf").as_slice()),
        ]);
        Theme::change(ThemeMode::Light, None, cx);
        Theme::global_mut(cx).font_family = "Inter".into();

        let store = cx.new(|_| Store::new(engine.clone()));
        let wins = Rc::new(RefCell::new(Windows::default()));
        apply_theme(store.read(cx).prefs.theme, cx);
        // follow the setting, and Windows itself when on System
        {
            let st = store.clone();
            cx.observe(&store, move |s, cx| {
                let t = s.read(cx).prefs.theme;
                apply_theme(t, cx);
            })
            .detach();
            cx.spawn(async move |cx| loop {
                cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                cx.update(|cx| {
                    let t = st.read(cx).prefs.theme;
                    apply_theme(t, cx);
                });
            })
            .detach();
        }

        // engine events -> store (both windows observe the store)
        let store_for_events = store.clone();
        cx.spawn(async move |cx| {
            while let Ok(ev) = events.recv().await {
                let _ = store_for_events.update(cx, |s, cx| s.apply(ev, cx));
            }
        })
        .detach();

        // Keep running as long as the widget lives; closing the main window just hides it.
        let wins_for_close = wins.clone();
        let store_q = store.clone();
        let store_u = store.clone();
        #[allow(unused_variables)]
        let store_floating = move |cx: &App| !store_q.read(cx).prefs.desktop_mode;
        cx.on_window_closed(move |cx, closed| {
            let mut w = wins_for_close.borrow_mut();
            if let Some((h, _)) = &w.main {
                if h.window_id() == closed {
                    w.main = None;
                    // closing the window is a fine moment to switch to a downloaded update
                    if store_u.read(cx).update_ready.is_some() {
                        drop(w);
                        restart(false, cx);
                        return;
                    }
                }
            }
            // on Windows the tray icon keeps midmail alive (floating widget is invisible until needed)
            #[cfg(not(windows))]
            if cx.windows().is_empty() && !store_floating(cx) {
                cx.quit();
            }
        })
        .detach();

        #[cfg(windows)]
        setup_tray(&store, &wins, cx);
        setup_floating(&store, &wins, cx);
        setup_updates(&store, &wins, cx);

        if !background {
            open_main(&store, &wins, None, cx);
        }
        if cfg.widget_enabled || background {
            open_widget(&store, &wins, cx);
        }
        // MIDMAIL_WIDGET=peek|panel|notch|slide opens a floating shape right away (for screenshots)
        if let Ok(v) = std::env::var("MIDMAIL_WIDGET") {
            let shape = match v.as_str() { "mini" => Shape::Mini, "panel" => Shape::Panel, "notch" => Shape::Notch, "slide" => Shape::Slide, _ => Shape::Peek };
            store.update(cx, |s, _| {
                if s.last_alert.is_none() {
                    s.last_alert = s.otps.first().cloned().map(store::Alert::Code).or_else(|| s.recent.first().cloned().map(store::Alert::Mail));
                }
            });
            swap_widget(&store, &wins, shape, cx);
        }
        if !background {
            cx.activate(true);
        }
    });
}


// Lucide icons the UI uses beyond the kit's default set.
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [AlarmClock, ArrowDown, ArrowLeft, ArrowUp, UserRound, ChevronDown, ExternalLink, KeyRound, AppWindow, Ban, Bell, BellOff, Calendar, Check, Circle, Clock, Copy, Image, Mail, Minus, Paperclip, PenLine, Pin, PinOff, Plus, RefreshCw, Reply, Send, Settings, Sparkles, Square, Trash, Undo2, X]
);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if path == "brand/fillet.svg" {
            return Ok(Some(std::borrow::Cow::Borrowed(include_bytes!("../assets/fillet.svg"))));
        }
        if let Some(b) = ExtraIcons.load(path)? {
            return Ok(Some(b));
        }
        gpui_kit::assets::Assets.load(path)
    }
    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut v = gpui_kit::assets::Assets.list(path)?;
        v.extend(ExtraIcons.list(path)?);
        v.sort();
        v.dedup();
        Ok(v)
    }
}
