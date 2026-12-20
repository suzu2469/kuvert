//! kuvert: the decision queue as a desktop app (GPUI). Renders the fictional
//! sample; sends nothing anywhere.
//!
//! `KUVERT_EXIT_AFTER_MS=<n>` quits cleanly n ms after the window first
//! draws (CI smoke runs). `KUVERT_SCRIPT="j enter a"` plays those keys
//! through the keyboard handler after launch (screenshot runs).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod icons;
mod live;
mod overlay;
mod screens;
mod theme;
mod ui;

use gpui_kit::*;

fn main() {
    gpui_kit::application()
        .with_assets(icons::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(820.)),
                    cx,
                ))),
                window_min_size: Some(size(px(960.), px(600.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("kuvert".into()),
                    ..Default::default()
                }),
                app_id: Some("kuvert".into()),
                ..Default::default()
            };
            let opened = match app::open_core() {
                Some(core) => gpui_kit::open_window(options, cx, |window, cx| {
                    cx.new(|cx| app::Kuvert::new(core, window, cx))
                })
                .map(|_| ()),
                None => gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| app::AlreadyRunning))
                    .map(|_| ()),
            };
            opened.expect("failed to open window");
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            #[cfg(target_os = "macos")]
            menu::install(cx);
            cx.activate(true);
        });
}

/// macOS app menu, so ⌘Q quits.
#[cfg(target_os = "macos")]
mod menu {
    use gpui_kit::*;

    gpui_kit::actions!(kuvert, [Quit]);

    pub fn install(cx: &mut App) {
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus([Menu::new("kuvert").items([MenuItem::action("kuvert を終了", Quit)])]);
    }
}
