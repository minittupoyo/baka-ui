use std::path::PathBuf;

use anyhow::Result;
use gpui::Context;
use zbus::Connection;

use super::dbus::{self, Changes, Properties, Variant, signals};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    bus_name: String,
    pub title: String,
    pub artist: String,
    pub art: Option<PathBuf>,
    pub playing: bool,
}

#[derive(Default)]
pub struct Media {
    pub track: Option<Track>,
}

#[derive(Clone, Copy)]
pub enum Control {
    Previous,
    PlayPause,
    Next,
}

impl Media {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let result: Result<()> = async {
                let bus = Connection::session().await?;
                let mut changes = Changes::new(
                    &bus,
                    [
                        signals(None).path(PATH).build()?,
                        signals(Some("org.freedesktop.DBus"))
                            .member("NameOwnerChanged")
                            .arg0ns("org.mpris.MediaPlayer2")
                            .build()?,
                    ],
                )
                .await?;
                loop {
                    let track = read(&bus).await?;
                    this.update(cx, |this, cx| {
                        if this.track != track {
                            this.track = track;
                            cx.notify();
                        }
                    })?;
                    if !changes.next(cx.background_executor()).await {
                        return Ok(());
                    }
                }
            }
            .await;
            if let Err(error) = result {
                log::warn!("media: {error:#}");
            }
        })
        .detach();
        Self::default()
    }

    pub fn control(&self, control: Control, cx: &mut Context<Self>) {
        let Some(track) = &self.track else {
            return;
        };
        let player = track.bus_name.clone();
        let method = match control {
            Control::Previous => "Previous",
            Control::PlayPause => "PlayPause",
            Control::Next => "Next",
        };
        cx.spawn(async move |_, _| {
            let result: Result<()> = async {
                Connection::session()
                    .await?
                    .call_method(Some(player.as_str()), PATH, Some(PLAYER), method, &())
                    .await?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                log::error!("media {method}: {error:#}");
            }
        })
        .detach();
    }
}

async fn read(bus: &Connection) -> Result<Option<Track>> {
    let names: Vec<String> = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "ListNames",
            &(),
        )
        .await?
        .body()
        .deserialize()?;

    let mut best: Option<Track> = None;
    // playerctldは他のプレイヤーの写し
    for name in names
        .into_iter()
        .filter(|name| name.starts_with(PREFIX) && !name.ends_with(".playerctld"))
    {
        let Ok(properties) = dbus::properties(bus, &name, PATH, PLAYER).await else {
            continue;
        };
        if let Some(track) = parse(name, properties)
            && (track.playing || best.is_none())
        {
            let playing = track.playing;
            best = Some(track);
            if playing {
                break;
            }
        }
    }
    Ok(best)
}

fn parse(bus_name: String, mut properties: Properties) -> Option<Track> {
    let status: String = dbus::take(&mut properties, "PlaybackStatus")?;
    let metadata = Variant::from(properties.remove("Metadata")?);
    let mut metadata = Properties::try_from(metadata).ok()?;
    let title: String = dbus::take(&mut metadata, "xesam:title").unwrap_or_default();
    if status == "Stopped" || title.is_empty() {
        return None;
    }
    Some(Track {
        bus_name,
        title,
        artist: dbus::take::<Vec<String>>(&mut metadata, "xesam:artist")
            .unwrap_or_default()
            .join(", "),
        art: dbus::take::<String>(&mut metadata, "mpris:artUrl").and_then(|url| file_path(&url)),
        playing: status == "Playing",
    })
}

/// `file://`のURLか絶対パスをパスにする
pub fn file_path(url: &str) -> Option<PathBuf> {
    let Some(encoded) = url.strip_prefix("file://") else {
        return url.starts_with('/').then(|| url.into());
    };
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut rest = encoded.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let decoded = (byte == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        bytes.push(decoded.unwrap_or(byte));
        rest = if decoded.is_some() { &tail[2..] } else { tail };
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_urls() {
        assert_eq!(
            file_path("file:///tmp/a%20b.png"),
            Some("/tmp/a b.png".into())
        );
        assert_eq!(file_path("file:///tmp/100%"), Some("/tmp/100%".into()));
        assert_eq!(file_path("/tmp/a.png"), Some("/tmp/a.png".into()));
        assert_eq!(file_path("https://example.com/a.png"), None);
    }
}
