pub mod apps;
pub mod audio;
pub mod battery;
pub mod bluetooth;
pub mod brightness;
mod dbus;
pub mod media;
pub mod network;
pub mod notifications;
pub mod session;
pub mod wallpaper;

use std::process::Command;

use anyhow::{Context as _, Result, bail};
use gpui::{App, AppContext as _, Entity, Global};

use crate::compositor::Compositor;

#[derive(Clone)]
pub struct Services {
    pub compositor: Entity<Compositor>,
    pub apps: Entity<apps::Apps>,
    pub audio: Entity<audio::Audio>,
    pub battery: Entity<battery::Battery>,
    pub bluetooth: Entity<bluetooth::Bluetooth>,
    pub brightness: Entity<brightness::Brightness>,
    pub media: Entity<media::Media>,
    pub network: Entity<network::Network>,
    pub notifications: Entity<notifications::Notifications>,
    pub wallpaper: Entity<wallpaper::Wallpaper>,
}

impl Global for Services {}

impl Services {
    pub fn init(cx: &mut App) {
        let services = Self {
            compositor: cx.new(Compositor::new),
            apps: cx.new(apps::Apps::new),
            audio: cx.new(audio::Audio::new),
            battery: cx.new(battery::Battery::new),
            bluetooth: cx.new(bluetooth::Bluetooth::new),
            brightness: cx.new(brightness::Brightness::new),
            media: cx.new(media::Media::new),
            network: cx.new(network::Network::new),
            notifications: cx.new(notifications::Notifications::new),
            wallpaper: cx.new(wallpaper::Wallpaper::new),
        };
        cx.set_global(services);
    }

    pub fn get(cx: &App) -> Self {
        cx.global::<Self>().clone()
    }
}

fn command(program: &str, arguments: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(arguments)
        .env("LC_ALL", "C")
        .output()
        .with_context(|| format!("failed to run {program}"))?;
    if !output.status.success() {
        bail!(
            "{program} {}: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
