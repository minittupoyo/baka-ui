use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use anyhow::Result;
use gpui::{App, Context, RenderImage};
use image::{Frame, RgbaImage};
use zbus::{Connection, connection::Builder, fdo::RequestNameFlags, interface};

use super::{
    Services,
    dbus::{self, OwnedVariant, Properties, Variant},
    media::file_path,
};
use crate::config::{Store, config};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const HISTORY: usize = 100;

#[derive(Clone)]
pub enum Picture {
    Path(PathBuf),
    /// アイコン名。テーマから探す
    Named(String),
    Data(Arc<RenderImage>),
}

#[derive(Clone)]
pub struct Notification {
    pub id: u32,
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub picture: Option<Picture>,
    /// キーと表示名。クリック時の`default`は含まない
    pub actions: Vec<(String, String)>,
    pub has_default: bool,
    pub critical: bool,
    pub received: jiff::Zoned,
    transient: bool,
    resident: bool,
    timeout: i32,
}

#[derive(Clone, Copy)]
enum CloseReason {
    Expired = 1,
    Dismissed = 2,
    Requested = 3,
}

enum Event {
    Added(Box<Notification>),
    Closed(u32),
}

#[derive(Default)]
pub struct Notifications {
    /// 新しい順
    pub items: Vec<Notification>,
    pub popups: Vec<u32>,
    pub unread: usize,
    pub hovered: Option<u32>,
    connection: Option<Connection>,
    /// 同じIDが更新されたとき、古いタイマーを無効にする
    generations: HashMap<u32, u32>,
}

impl Notifications {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (sender, events) = async_channel::unbounded();
        cx.spawn(async move |this, cx| {
            match serve(sender).await {
                Ok(connection) => {
                    this.update(cx, |this, _| this.connection = Some(connection))
                        .ok();
                }
                Err(error) => log::error!("notification server: {error:#}"),
            }
            while let Ok(event) = events.recv().await {
                let handled = this.update(cx, |this, cx| match event {
                    Event::Added(notification) => this.add(*notification, cx),
                    Event::Closed(id) => this.close(id, CloseReason::Requested, cx),
                });
                if handled.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self::default()
    }

    pub fn get(&self, id: u32) -> Option<&Notification> {
        self.items.iter().find(|item| item.id == id)
    }

    fn add(&mut self, notification: Notification, cx: &mut Context<Self>) {
        let id = notification.id;
        let timeout = if notification.critical || notification.timeout == 0 {
            None
        } else if notification.timeout > 0 {
            Some(Duration::from_millis(notification.timeout as u64))
        } else {
            Some(Duration::from_secs(
                config(cx).notifications.timeout_seconds,
            ))
        };
        let silent = cx.global::<Store>().do_not_disturb && !notification.critical;

        self.items.retain(|item| item.id != id);
        self.items.insert(0, notification);
        for dropped in self.items.split_off(self.items.len().min(HISTORY)) {
            self.popups.retain(|popup| *popup != dropped.id);
            self.emit_closed(dropped.id, CloseReason::Expired, cx);
        }
        self.unread = (self.unread + 1).min(self.items.len());

        if !silent {
            if !self.popups.contains(&id) {
                self.popups.insert(0, id);
            }
            let generation = self.generations.entry(id).or_default();
            *generation += 1;
            let generation = *generation;
            if let Some(timeout) = timeout {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(timeout).await;
                    // 読んでいる間は消さない
                    while let Ok(false) =
                        this.update(cx, |this, cx| this.expire(id, generation, cx))
                    {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// 後で再試行すべきならfalse
    fn expire(&mut self, id: u32, generation: u32, cx: &mut Context<Self>) -> bool {
        if self.generations.get(&id) != Some(&generation) {
            return true;
        }
        if self.hovered == Some(id) {
            return false;
        }
        self.generations.remove(&id);
        if self.get(id).is_some_and(|item| item.transient) {
            self.close(id, CloseReason::Expired, cx);
        } else {
            self.popups.retain(|popup| *popup != id);
            cx.notify();
        }
        true
    }

    fn close(&mut self, id: u32, reason: CloseReason, cx: &mut Context<Self>) {
        let count = self.items.len();
        self.items.retain(|item| item.id != id);
        if self.items.len() == count {
            return;
        }
        self.popups.retain(|popup| *popup != id);
        self.generations.remove(&id);
        if self.hovered == Some(id) {
            self.hovered = None;
        }
        self.unread = self.unread.min(self.items.len());
        self.emit_closed(id, reason, cx);
        cx.notify();
    }

    pub fn dismiss(&mut self, id: u32, cx: &mut Context<Self>) {
        self.close(id, CloseReason::Dismissed, cx);
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        for id in self.items.iter().map(|item| item.id).collect::<Vec<_>>() {
            self.dismiss(id, cx);
        }
    }

    /// センターを開いたとき。ポップアップも片付ける
    pub fn mark_read(&mut self, cx: &mut Context<Self>) {
        self.unread = 0;
        self.popups.clear();
        cx.notify();
    }

    pub fn activate(&mut self, id: u32, action: &str, cx: &mut Context<Self>) {
        let Some(item) = self.get(id) else {
            return;
        };
        let resident = item.resident;
        self.emit("ActionInvoked", (id, action.to_owned()), cx);
        if !resident {
            self.dismiss(id, cx);
        }
    }

    pub fn toggle_do_not_disturb(cx: &mut App) {
        Store::update(cx, |store| store.do_not_disturb ^= true);
        Services::get(cx).notifications.update(cx, |this, cx| {
            if cx.global::<Store>().do_not_disturb {
                this.popups.clear();
            }
            cx.notify();
        });
    }

    fn emit_closed(&self, id: u32, reason: CloseReason, cx: &App) {
        self.emit("NotificationClosed", (id, reason as u32), cx);
    }

    fn emit<B>(&self, signal: &'static str, body: B, cx: &App)
    where
        B: serde::Serialize + zbus::wire::DynamicType + Send + Sync + 'static,
    {
        let Some(connection) = self.connection.clone() else {
            return;
        };
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = connection
                    .emit_signal(None::<&str>, PATH, NAME, signal, &body)
                    .await
                {
                    log::warn!("{signal}: {error}");
                }
            })
            .detach();
    }
}

struct Server {
    events: async_channel::Sender<Event>,
    next_id: AtomicU32,
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&'static str> {
        vec!["actions", "body", "icon-static", "persistence"]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("baka-ui", "baka-ui", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> u32 {
        let id = match replaces_id {
            0 => self.next_id.fetch_add(1, Ordering::Relaxed),
            id => id,
        };
        let mut hints = hints;
        let picture = picture(&mut hints, &app_icon);
        let (default, actions): (Vec<_>, Vec<_>) = actions
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[key, label]| (key.clone(), label.clone()))
            .partition(|(key, _)| key == "default");
        let notification = Notification {
            id,
            app_name,
            summary,
            body: plain_text(&body),
            picture,
            actions,
            has_default: !default.is_empty(),
            critical: dbus::take::<u8>(&mut hints, "urgency") == Some(2),
            received: jiff::Zoned::now(),
            transient: dbus::take(&mut hints, "transient").unwrap_or(false),
            resident: dbus::take(&mut hints, "resident").unwrap_or(false),
            timeout: expire_timeout,
        };
        _ = self.events.send(Event::Added(Box::new(notification))).await;
        id
    }

    async fn close_notification(&self, id: u32) {
        _ = self.events.send(Event::Closed(id)).await;
    }
}

async fn serve(events: async_channel::Sender<Event>) -> Result<Connection> {
    let server = Server {
        events,
        next_id: AtomicU32::new(1),
    };
    let connection = Builder::session().serve_at(PATH, server).build().await?;
    // 他のデーモンが動いていれば、終了したときに引き継ぐ
    let reply = connection
        .request_name_with_flags(NAME, RequestNameFlags::empty())
        .await?;
    if reply == zbus::fdo::RequestNameReply::InQueue {
        log::warn!("another notification daemon is running; waiting for it to exit");
    }
    Ok(connection)
}

fn picture(hints: &mut Properties, app_icon: &str) -> Option<Picture> {
    for key in ["image-data", "image_data", "icon_data"] {
        if let Some(value) = hints.remove(key)
            && let Some(image) = decode(value)
        {
            return Some(Picture::Data(image));
        }
    }
    let hint: Option<String> =
        dbus::take(hints, "image-path").or_else(|| dbus::take(hints, "image_path"));
    let name = hint
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| app_icon.into());
    if name.is_empty() {
        return None;
    }
    Some(match file_path(&name) {
        Some(path) => Picture::Path(path),
        None => Picture::Named(name),
    })
}

fn decode(value: OwnedVariant) -> Option<Arc<RenderImage>> {
    let (width, height, stride, _alpha, bits, channels, data) =
        <(i32, i32, i32, bool, i32, i32, Vec<u8>)>::try_from(Variant::from(value)).ok()?;
    to_image(width, height, stride, bits, channels, &data)
}

fn to_image(
    width: i32,
    height: i32,
    stride: i32,
    bits: i32,
    channels: i32,
    data: &[u8],
) -> Option<Arc<RenderImage>> {
    let [width, height, stride, channels] =
        [width, height, stride, channels].map(|value| usize::try_from(value).unwrap_or(0));
    if bits != 8 || !(3..=4).contains(&channels) || width == 0 || height == 0 {
        return None;
    }
    let row_length = width.checked_mul(channels)?;
    if stride < row_length
        || data.len() < stride.checked_mul(height - 1)?.checked_add(row_length)?
    {
        return None;
    }
    // RenderImageはBGRA
    let pixels: Vec<u8> = data
        .chunks(stride)
        .take(height)
        .flat_map(|row| row[..row_length].chunks_exact(channels))
        .flat_map(|pixel| {
            [
                pixel[2],
                pixel[1],
                pixel[0],
                pixel.get(3).copied().unwrap_or(255),
            ]
        })
        .collect();
    let image = RgbaImage::from_raw(width as u32, height as u32, pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(image)])))
}

/// 本文のマークアップを取り除く
fn plain_text(body: &str) -> String {
    const TAGS: [&str; 5] = ["b", "i", "u", "a", "img"];
    let mut text = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let name: String = rest[1..]
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        match rest.find('>') {
            Some(end) if TAGS.contains(&name.to_lowercase().as_str()) => rest = &rest[end + 1..],
            Some(end) if name.eq_ignore_ascii_case("br") => {
                text.push('\n');
                rest = &rest[end + 1..];
            }
            _ => {
                text.push('<');
                rest = &rest[1..];
            }
        }
    }
    text.push_str(rest);
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markup() {
        assert_eq!(
            plain_text("<b>太字</b> &amp; <a href=\"x\">link</a><br/>2 < 3 &lt;b&gt;"),
            "太字 & link\n2 < 3 <b>"
        );
    }

    #[test]
    fn rejects_malformed_images() {
        assert!(to_image(2, 2, 8, 8, 4, &[0; 15]).is_none());
        assert!(to_image(-1, 2, 8, 8, 4, &[0; 16]).is_none());
        assert!(to_image(2, 2, 4, 8, 4, &[0; 16]).is_none());
        assert!(to_image(2, 2, 8, 8, 4, &[0; 16]).is_some());
    }

    #[test]
    fn converts_padded_rgb_rows() {
        let image = to_image(1, 2, 4, 8, 3, &[1, 2, 3, 0, 4, 5, 6]).unwrap();
        assert_eq!(image.as_bytes(0).unwrap(), [3, 2, 1, 255, 6, 5, 4, 255]);
    }
}
