use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    thread,
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use gpui::App;

use crate::{
    services::{Services, notifications::Notifications},
    ui::overlay::{self, Kind},
};

pub const USAGE: &str = "\
使い方: baka-ui [コマンド]

コマンドなしで起動するとシェルが常駐する。

  toggle <launcher|quick|sound|notifications|wallpapers>
  wallpaper <パス|next>
  dnd                  おやすみモードを切り替える
  quit";

#[derive(Debug, PartialEq)]
pub enum Command {
    Toggle(Kind),
    Wallpaper(PathBuf),
    NextWallpaper,
    DoNotDisturb,
    Quit,
}

impl Command {
    pub fn parse(arguments: &[&str]) -> Option<Self> {
        Some(match arguments {
            ["toggle", name] => Self::Toggle(Kind::parse(name)?),
            ["wallpaper", "next"] => Self::NextWallpaper,
            ["wallpaper", path] => Self::Wallpaper(path.into()),
            ["dnd"] => Self::DoNotDisturb,
            ["quit"] => Self::Quit,
            _ => return None,
        })
    }

    pub fn run(self, cx: &mut App) {
        let wallpaper = Services::get(cx).wallpaper;
        match self {
            Self::Toggle(kind) => overlay::toggle(kind, None, None, cx),
            Self::Wallpaper(path) => wallpaper.update(cx, |this, cx| this.set(path, cx)),
            Self::NextWallpaper => wallpaper.update(cx, |this, cx| this.next(cx)),
            Self::DoNotDisturb => Notifications::toggle_do_not_disturb(cx),
            Self::Quit => cx.quit(),
        }
    }
}

fn path() -> Result<PathBuf> {
    let runtime = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?;
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-0".into());
    let display = display.rsplit('/').next().unwrap_or_default();
    Ok(PathBuf::from(runtime).join(format!("baka-ui.{display}.sock")))
}

/// 引数をタブ区切りの1行で送る
pub fn send(arguments: &[&str]) -> Result<()> {
    let mut arguments: Vec<String> = arguments.iter().map(|&text| text.into()).collect();
    if let [command, target] = arguments.as_mut_slice()
        && command == "wallpaper"
        && target != "next"
    {
        let path = std::fs::canonicalize(&*target).with_context(|| target.clone())?;
        *target = path.to_str().context("path is not UTF-8")?.into();
    }
    let mut socket = UnixStream::connect(path()?).context("baka-ui is not running")?;
    writeln!(socket, "{}", arguments.join("\t"))?;
    let mut reply = String::new();
    socket.read_to_string(&mut reply)?;
    if reply.trim() != "ok" {
        bail!("{}", reply.trim());
    }
    Ok(())
}

pub fn listen() -> Result<async_channel::Receiver<Command>> {
    let path = path()?;
    if UnixStream::connect(&path).is_ok() {
        bail!("baka-ui is already running");
    }
    _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| path.display().to_string())?;
    let (sender, receiver) = async_channel::unbounded();
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            if let Err(error) = handle(socket, &sender) {
                log::warn!("ipc: {error:#}");
            }
        }
    });
    Ok(receiver)
}

fn handle(mut socket: UnixStream, sender: &async_channel::Sender<Command>) -> Result<()> {
    // 応答しないクライアントで止まらないようにする
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut line = String::new();
    BufReader::new((&socket).take(8192)).read_line(&mut line)?;
    if line.is_empty() {
        return Ok(());
    }
    let arguments: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
    match Command::parse(&arguments) {
        Some(command) => {
            socket.write_all(b"ok\n")?;
            sender.send_blocking(command)?;
        }
        None => socket.write_all(b"unknown command\n")?,
    }
    Ok(())
}

pub fn cleanup() {
    if let Ok(path) = path() {
        _ = std::fs::remove_file(path);
    }
}
