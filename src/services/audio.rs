use std::{
    io::{BufRead, BufReader},
    os::unix::process::CommandExt as _,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use gpui::Context;

use super::command;

const SINK: &str = "@DEFAULT_AUDIO_SINK@";
const SOURCE: &str = "@DEFAULT_AUDIO_SOURCE@";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub volume: f32,
    pub muted: bool,
}

#[derive(Default)]
pub struct Audio {
    pub output: Option<Level>,
    pub input: Option<Level>,
    pending: Option<f32>,
    applying: bool,
}

impl Audio {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let changes = watch();
        cx.spawn(async move |this, cx| {
            loop {
                let levels = cx
                    .background_executor()
                    .spawn(async { (level(SINK), level(SOURCE)) })
                    .await;
                let updated = this.update(cx, |this, cx| {
                    if !this.applying && (this.output, this.input) != levels {
                        (this.output, this.input) = levels;
                        cx.notify();
                    }
                });
                if updated.is_err() || changes.recv().await.is_err() {
                    break;
                }
                while changes.try_recv().is_ok() {}
            }
        })
        .detach();
        Self::default()
    }

    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        let Some(output) = &mut self.output else {
            return;
        };
        output.volume = volume;
        output.muted = false;
        self.pending = Some(volume);
        cx.notify();
        if self.applying {
            return;
        }
        self.applying = true;
        cx.spawn(async move |this, cx| {
            run(cx, vec!["set-mute", SINK, "0"]).await;
            // 適用中に届いた値は最新だけを使う
            while let Ok(Some(volume)) = this.update(cx, |this, _| {
                let next = this.pending.take();
                this.applying = next.is_some();
                next
            }) {
                run(cx, vec!["set-volume", SINK, &format!("{volume:.2}")]).await;
            }
        })
        .detach();
    }

    pub fn toggle_output(&mut self, cx: &mut Context<Self>) {
        if let Some(output) = &mut self.output {
            output.muted = !output.muted;
            toggle_mute(SINK, cx);
        }
    }

    pub fn toggle_input(&mut self, cx: &mut Context<Self>) {
        if let Some(input) = &mut self.input {
            input.muted = !input.muted;
            toggle_mute(SOURCE, cx);
        }
    }
}

fn toggle_mute(node: &'static str, cx: &mut Context<Audio>) {
    cx.notify();
    cx.spawn(async move |_, cx| run(cx, vec!["set-mute", node, "toggle"]).await)
        .detach();
}

async fn run(cx: &gpui::AsyncApp, arguments: Vec<&str>) {
    let arguments: Vec<String> = arguments.into_iter().map(Into::into).collect();
    cx.background_executor()
        .spawn(async move {
            let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
            if let Err(error) = command("wpctl", &arguments) {
                log::error!("{error:#}");
            }
        })
        .await;
}

fn level(node: &str) -> Option<Level> {
    parse(&command("wpctl", &["get-volume", node]).ok()?)
}

/// `Volume: 0.45 [MUTED]`
fn parse(text: &str) -> Option<Level> {
    Some(Level {
        volume: text.split_whitespace().nth(1)?.parse().ok()?,
        muted: text.contains("[MUTED]"),
    })
}

fn watch() -> async_channel::Receiver<()> {
    let (sender, receiver) = async_channel::unbounded();
    thread::spawn(move || {
        loop {
            let mut command = Command::new("pactl");
            command
                .arg("subscribe")
                .env("LC_ALL", "C")
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            // シェルの終了後に残らないようにする
            // SAFETY: prctlはasync-signal-safe
            unsafe {
                command.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    Ok(())
                });
            }
            if let Ok(mut child) = command.spawn() {
                let stdout = child.stdout.take().expect("piped stdout");
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    // クライアントの接続はwpctl自身でも起きるので見ない
                    let relevant = [" on sink ", " on source ", " on server"]
                        .iter()
                        .any(|kind| line.contains(kind));
                    if relevant && sender.send_blocking(()).is_err() {
                        _ = child.kill();
                        return;
                    }
                }
                _ = child.wait();
            }
            thread::sleep(Duration::from_secs(3));
            if sender.send_blocking(()).is_err() {
                return;
            }
        }
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpctl_output() {
        assert_eq!(
            parse("Volume: 0.45\n"),
            Some(Level {
                volume: 0.45,
                muted: false
            })
        );
        assert!(parse("Volume: 1.00 [MUTED]\n").unwrap().muted);
        assert_eq!(parse(""), None);
    }
}
