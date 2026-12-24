// On Windows (release builds) don't open a console next to the window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[macro_use]
mod i18n;
mod app;
mod calc;
mod data;
mod db;
mod report;

pub const APP_NAME: &str = "My Portfolio Analysis";

use gpui::{AppContext, Bounds, WindowBounds, WindowDecorations, WindowOptions, px, size};
use gpui_component::{Root, TitleBar};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // MPA_X11=1 forces the X11 backend (useful on problematic Wayland sessions)
    #[cfg(target_os = "linux")]
    let base = if std::env::var("MPA_X11").as_deref() == Ok("1") {
        gpui_platform::linux(gpui::WindowingModes::X11)
    } else {
        gpui_platform::application()
    };
    #[cfg(not(target_os = "linux"))]
    let base = gpui_platform::application();
    let app = base.with_assets(gpui_kit_assets::AllAssets);
    app.run(move |cx| {
        gpui_component::init(cx);
        let bounds = Bounds::centered(None, size(px(1320.), px(900.)), cx);
        let task = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.), px(600.))),
                // Custom title bar (gpui-component's TitleBar) with minimise / maximise /
                // close buttons and window dragging. This works the same on GNOME (Wayland
                // without server-side decorations), KDE, X11 and Windows.
                window_decorations: Some(WindowDecorations::Client),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    ..TitleBar::title_bar_options()
                }),
                app_owns_titlebar_drag: true,
                app_id: Some("my-portfolio-analysis".into()),
                ..Default::default()
            },
            |window, cx| {
                let view = cx.new(|cx| app::PortfolioApp::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        );
        cx.spawn(async move |_| {
            if let Err(e) = task.await {
                eprintln!("Could not open the window: {e:#}");
                std::process::exit(1);
            }
        })
        .detach();
        cx.activate(true);
    });
}
