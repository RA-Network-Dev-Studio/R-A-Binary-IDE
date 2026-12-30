use anyhow::Result;
use gpui::{
    point, prelude::*, px, size, App, Application, Bounds, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};

use crate::state::IdeState;
use crate::ui::workspace::WorkspaceView;

const APP_TITLE: &str = "R&A Binary IDE";

#[derive(Debug, thiserror::Error)]
enum StartupError {
    #[error("could not open the main window: {0}")]
    Window(String),
}

fn open_main_window(cx: &mut App) -> Result<(), StartupError> {
    let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(1180.0), px(700.0))),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_TITLE.into()),
            // `ui::titlebar` draws the bar on every platform.
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(14.0))),
        }),
        window_background: WindowBackgroundAppearance::Blurred,
        app_id: Some("ra-binary-ide".to_string()),
        ..Default::default()
    };

    cx.open_window(options, |window, cx| {
        let state = cx.new(|_| IdeState::new());
        let view = cx.new(|cx| WorkspaceView::new(state, cx));
        view.read(cx).focus(window);
        view
    })
    .map_err(|error| StartupError::Window(format!("{error:#}")))?;

    Ok(())
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        if let Err(error) = open_main_window(cx) {
            eprintln!("{error}");
            std::process::exit(1);
        }

        cx.activate(true);
    });
}
