#![windows_subsystem = "windows"]

mod bridge;
mod docker;
mod state;
mod ui;

use gpui_kit::{
    component::{Theme, ThemeMode},
    *,
};

fn main() {
    let (send, commands) = async_channel::unbounded();
    let (events, receive) = async_channel::bounded(32);
    let worker = std::thread::spawn(move || match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime.block_on(docker::run(commands, events)),
        Err(_) => {
            let _ = events.try_send(docker::Event::ConnectionChanged(
                Err("Tokio no disponible"),
                None,
                false,
            ));
        }
    });

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            let shutdown = receive.clone();
            cx.on_app_quit(move |_| {
                shutdown.close();
                async {}
            })
            .detach();
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(900.), px(500.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Berth".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| state::State::new(send, receive, window, cx)),
            )
            .detach_and_log_err(cx);
        });
    // Let Tokio close the pipe and reap WSL clients after the UI loop exits.
    let _ = worker.join();
}
