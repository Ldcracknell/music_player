mod backend;
mod cache;
mod cdp;
mod chromium;
mod model;
mod mpris;
mod ui;

use std::time::Duration;

use futures_util::future::{Either, select};
use gpui::{
    App, AppContext, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use tracing_subscriber::EnvFilter;

use crate::model::BackendCommand;
use crate::ui::AppleMusicApp;
use crate::ui::icons::EmbeddedIcons;

fn main() {
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("apple_music_gpui=info,warn"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();

    if std::env::args().any(|a| a == "--smoke-test") {
        if let Err(err) = backend::run_smoke_test_blocking() {
            eprintln!("smoke test failed: {err:#}");
            std::process::exit(1);
        }
        return;
    }

    let backend = backend::start_backend();
    let shutdown_tx = backend.cmd_tx.clone();

    gpui_platform::application()
        .with_assets(EmbeddedIcons)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            cx.set_app_identity("apple-music-gpui", "Apple Music");

            let shutdown_tx_quit = shutdown_tx.clone();
            let executor = cx.background_executor().clone();
            cx.on_app_quit(move |_| {
                let (ack_tx, ack_rx) = async_channel::bounded::<()>(1);
                let _ = shutdown_tx_quit.send(BackendCommand::Shutdown(Some(ack_tx)));
                let timer = executor.timer(Duration::from_millis(2500));
                async move {
                    let recv = std::pin::pin!(ack_rx.recv());
                    let timeout = std::pin::pin!(timer);
                    match select(recv, timeout).await {
                        Either::Left(_) | Either::Right(_) => (),
                    }
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1240.), px(820.)), cx);
            let open_task = cx.open_window(
                WindowOptions {
                    app_id: Some("apple-music-gpui".to_string()),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(900.), px(600.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Apple Music".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    let view = cx.new(|cx| AppleMusicApp::new(backend, cx));
                    let focus = view.read(cx).focus_handle.clone();
                    window.focus(&focus, cx);
                    view
                },
            );

            cx.spawn(async move |_| {
                if let Err(err) = open_task.await {
                    tracing::error!("failed to open Apple Music window: {err:#}");
                }
            })
            .detach();
            cx.activate(true);
        });
}
