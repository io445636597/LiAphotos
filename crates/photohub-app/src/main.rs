#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod gallery;
mod images;
mod messages;
mod pixiv;
mod shell;
mod theme;
mod ui;
mod util;

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, WindowBounds, WindowOptions, px, size};

const APP_NAME: &str = "LiAphotos";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "-pixiv-callback") {
        if let Some(url) = args.get(i + 1) {
            let dir = photohub_core::settings::config_dir();
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("pixiv-callback.txt"), url.trim());
        }
        return;
    }

    gpui_kit::application()
        // 默认图标包只有组件用到的子集；外壳用到的 Images / Activity / Clock 等在完整图标库里。
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            theme::install(cx);
            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // 接管系统标题栏：Windows 上隐藏原生标题栏，由应用自绘红绿灯。
                    titlebar: Some(gpui_kit::TitlebarOptions {
                        title: Some(APP_NAME.into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    app_owns_titlebar_drag: true,
                    window_min_size: Some(size(px(1024.0), px(680.0))),
                    ..Default::default()
                },
                cx,
                move |window, cx| {
                    let view = cx.new(|cx| app::AppView::new(window, cx));
                    view.update(cx, |view, cx| view.start(window, cx));
                    view
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
