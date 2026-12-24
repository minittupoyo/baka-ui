mod assets;
mod compositor;
mod config;
mod ipc;
mod services;
mod theme;
mod ui;

use std::{process::ExitCode, sync::Arc};

use anyhow::Result;
use gpui::{App, QuitMode};

use crate::{
    config::{Config, Settings, Store},
    services::Services,
    theme::Theme,
};

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let result = match arguments.as_slice() {
        [] => run(),
        ["help" | "-h" | "--help"] => {
            println!("{}", ipc::USAGE);
            Ok(())
        }
        arguments if ipc::Command::parse(arguments).is_some() => ipc::send(arguments),
        _ => {
            eprintln!("{}", ipc::USAGE);
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("baka-ui: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// 既定では解放済みの壁紙の領域が再利用されずに残り、替えるたびに使用量が増える
#[cfg(target_env = "gnu")]
fn limit_heap_growth() {
    const THRESHOLD: libc::c_int = 256 * 1024;
    // SAFETY: スレッドを作る前に呼んでいる
    unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, THRESHOLD) };
}

#[cfg(not(target_env = "gnu"))]
fn limit_heap_growth() {}

fn run() -> Result<()> {
    limit_heap_growth();
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,baka_ui=info"),
    )
    .init();
    let config = Config::load()?;
    let commands = ipc::listen()?;

    gpui_platform::application()
        .with_assets(assets::Assets)
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            cx.set_global(Settings(Arc::new(config)));
            cx.set_global(Store::load());
            if let Err(error) = cx.text_system().add_fonts(assets::fonts()) {
                log::error!("failed to load fonts: {error:#}");
            }
            Theme::init(cx);
            Services::init(cx);
            ui::input::init(cx);
            ui::launcher::init(cx);
            ui::overlay::init(cx);
            ui::osd::init(cx);
            ui::popups::init(cx);
            ui::screens::init(cx);

            cx.spawn(async move |cx| {
                while let Ok(command) = commands.recv().await {
                    cx.update(|cx| command.run(cx));
                }
            })
            .detach();
        });
    ipc::cleanup();
    Ok(())
}
