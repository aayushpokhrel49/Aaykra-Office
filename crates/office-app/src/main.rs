mod workspace;

use std::path::PathBuf;

use gpui::{App, AppContext, Application, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};
use office_core::ThemeMode;
use office_ui::set_theme;

use workspace::Workspace;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let open_paths: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();

    Application::new().run(|cx: &mut App| {
        // Default to light theme (the user can toggle with the theme button).
        set_theme(cx, ThemeMode::Light);

        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Aaykra Office".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_window, cx: &mut App| {
                let ws = cx.new(|cx| Workspace::new(cx));
                // Open any files passed on the command line.
                for path in open_paths {
                    let ws_handle = ws.clone();
                    ws_handle.update(cx, |ws, cx| ws.open_path(path, cx));
                }
                ws
            },
        ) {
            eprintln!("failed to open window: {err}");
        }
        cx.activate(true);
    });
}