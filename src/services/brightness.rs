use std::{
    fs::{self, File},
    io::{Read as _, Seek as _},
    os::fd::AsRawFd as _,
    path::PathBuf,
    thread,
};

use anyhow::Result;
use gpui::Context;

pub struct Brightness {
    pub level: Option<f32>,
    device: Option<Device>,
    pending: Option<f32>,
    applying: bool,
}

#[derive(Clone)]
struct Device {
    path: PathBuf,
    max: u32,
}

impl Brightness {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            level: None,
            device: Device::find(),
            pending: None,
            applying: false,
        };
        this.level = this.device.as_ref().and_then(Device::level);
        if let Some(device) = this.device.clone() {
            let changes = device.watch();
            cx.spawn(async move |this, cx| {
                while changes.recv().await.is_ok() {
                    if this.update(cx, Self::refresh).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        this
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let level = self.device.as_ref().and_then(Device::level);
        if !self.applying && self.level != level {
            self.level = level;
            cx.notify();
        }
    }

    pub fn set(&mut self, level: f32, cx: &mut Context<Self>) {
        let Some(device) = self.device.clone() else {
            return;
        };
        // 真っ暗で操作不能になるのを防ぐ
        let level = level.max(0.02);
        self.level = Some(level);
        self.pending = Some(level);
        cx.notify();
        if self.applying {
            return;
        }
        self.applying = true;
        cx.spawn(async move |this, cx| {
            while let Ok(Some(level)) = this.update(cx, |this, _| {
                let next = this.pending.take();
                this.applying = next.is_some();
                next
            }) {
                if let Err(error) = device.set(level).await {
                    log::error!("failed to set brightness: {error:#}");
                }
            }
        })
        .detach();
    }
}

impl Device {
    fn find() -> Option<Self> {
        fs::read_dir("/sys/class/backlight")
            .ok()?
            .flatten()
            .find_map(|entry| {
                let path = entry.path();
                let max = fs::read_to_string(path.join("max_brightness")).ok()?;
                let max = max.trim().parse().ok().filter(|max| *max > 0)?;
                Some(Self { path, max })
            })
    }

    fn level(&self) -> Option<f32> {
        let value = fs::read_to_string(self.path.join("brightness")).ok()?;
        Some(value.trim().parse::<f32>().ok()? / self.max as f32)
    }

    fn watch(&self) -> async_channel::Receiver<()> {
        let (sender, receiver) = async_channel::unbounded();
        let path = self.path.join("actual_brightness");
        thread::spawn(move || {
            let watch = || -> std::io::Result<()> {
                let mut file = File::open(&path)?;
                loop {
                    // 読み直すまで次の変化は通知されない
                    file.rewind()?;
                    file.read_to_end(&mut Vec::new())?;
                    if sender.send_blocking(()).is_err() {
                        return Ok(());
                    }
                    let mut poll = libc::pollfd {
                        fd: file.as_raw_fd(),
                        events: libc::POLLPRI,
                        revents: 0,
                    };
                    // SAFETY: pollは有効なpollfdを1つ指し、fileは開いている
                    if unsafe { libc::poll(&mut poll, 1, -1) } < 0 {
                        let error = std::io::Error::last_os_error();
                        if error.kind() != std::io::ErrorKind::Interrupted {
                            return Err(error);
                        }
                    }
                }
            };
            if let Err(error) = watch() {
                log::warn!("brightness: {error}");
            }
        });
        receiver
    }

    async fn set(&self, level: f32) -> Result<()> {
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        let value = (level * self.max as f32).round() as u32;
        zbus::Connection::system()
            .await?
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1/session/auto",
                Some("org.freedesktop.login1.Session"),
                "SetBrightness",
                &("backlight", name.as_ref(), value),
            )
            .await?;
        Ok(())
    }
}
