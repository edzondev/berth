#![cfg_attr(not(test), windows_subsystem = "windows")]

mod apps;
mod bridge;
mod cluster;
mod consts;
mod docker;
mod instance;
mod linux;
mod requests;
mod run;
mod sandbox;
mod state;
mod strings;
mod theme;
mod timestamp;
mod transfer;
mod ui;
mod update;

use gpui_kit::*;
use std::{fs, io::Write, panic};

fn log_failure(message: impl std::fmt::Display) {
    if let Ok(root) = bridge::home()
        && fs::create_dir_all(&root).is_ok()
        && let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join("berth.log"))
    {
        let line = format!("{} {message}\n", timestamp::failure_time());
        let _ = file.write_all(line.as_bytes());
    }
}

fn install_panic_hook() {
    let default = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let message = info.payload_as_str().unwrap_or(strings::NO_PANIC_MESSAGE);
        if let Some(location) = info.location() {
            log_failure(format_args!("panic: {message} ({location})"));
        } else {
            log_failure(format_args!("panic: {message}"));
        }
        default(info);
    }));
}

fn main() {
    install_panic_hook();
    if !instance::claim() {
        return;
    }
    let (send, commands) = async_channel::unbounded();
    let (events, receive) = async_channel::bounded(32);
    let worker = std::thread::spawn(move || {
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(docker::run(commands, events)),
            Err(error) => {
                log_failure(format_args!("Tokio: {error}"));
                let _ = events.try_send(docker::Event::ConnectionChanged {
                    status: Err(strings::TOKIO_UNAVAILABLE),
                    distro: None,
                    can_install: false,
                    can_refresh: false,
                    wsl_required: false,
                });
            }
        }
    });

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(error) = theme::load_fonts(cx) {
                log_failure(format_args!("fonts: {error}"));
            }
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
                        title: Some(strings::APP.into()),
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
    if worker.join().is_ok()
        && let Err(error) = update::restart_if_requested()
    {
        log_failure(format_args!("{} · {error}", strings::RESTART_ERROR));
    }
}
