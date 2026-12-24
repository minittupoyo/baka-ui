use anyhow::Result;
use gpui::Context;
use zbus::{Connection, wire::OwnedObjectPath};

use super::dbus::{self, Changes, Variant, signals};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const PATH: &str = "/org/freedesktop/NetworkManager";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub has_wifi: bool,
    pub wifi_enabled: bool,
    /// 有線かどうかと接続名
    pub connection: Option<(bool, String)>,
}

#[derive(Default)]
pub struct Network {
    pub status: Status,
}

impl Network {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let result: Result<()> = async {
                let bus = Connection::system().await?;
                let mut changes =
                    Changes::new(&bus, [signals(Some(SERVICE)).path(PATH).build()?]).await?;
                loop {
                    let status = read(&bus).await?;
                    this.update(cx, |this, cx| {
                        if this.status != status {
                            this.status = status;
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
                log::warn!("network: {error:#}");
            }
        })
        .detach();
        Self::default()
    }

    pub fn toggle_wifi(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.status.wifi_enabled;
        self.status.wifi_enabled = enabled;
        cx.notify();
        cx.spawn(async move |_, _| {
            let result: Result<()> = async {
                let bus = Connection::system().await?;
                dbus::set_property(
                    &bus,
                    SERVICE,
                    PATH,
                    SERVICE,
                    "WirelessEnabled",
                    Variant::from(enabled),
                )
                .await
            }
            .await;
            if let Err(error) = result {
                log::error!("failed to toggle Wi-Fi: {error:#}");
            }
        })
        .detach();
    }
}

async fn read(bus: &Connection) -> Result<Status> {
    let mut manager = dbus::properties(bus, SERVICE, PATH, SERVICE).await?;

    let mut has_wifi = false;
    let devices: Vec<OwnedObjectPath> = dbus::take(&mut manager, "Devices").unwrap_or_default();
    for device in devices {
        // 列挙中に外れたデバイスは飛ばす
        let Ok(mut device) = dbus::properties(
            bus,
            SERVICE,
            device.as_str(),
            "org.freedesktop.NetworkManager.Device",
        )
        .await
        else {
            continue;
        };
        const WIFI: u32 = 2;
        has_wifi |= dbus::take::<u32>(&mut device, "DeviceType") == Some(WIFI);
    }

    let primary: Option<OwnedObjectPath> = dbus::take(&mut manager, "PrimaryConnection");
    let connection = match primary.filter(|path| path.as_str() != "/") {
        Some(path) => dbus::properties(
            bus,
            SERVICE,
            path.as_str(),
            "org.freedesktop.NetworkManager.Connection.Active",
        )
        .await
        .ok()
        .and_then(|mut active| {
            let kind: String = dbus::take(&mut active, "Type")?;
            Some((kind != "802-11-wireless", dbus::take(&mut active, "Id")?))
        }),
        None => None,
    };

    Ok(Status {
        has_wifi,
        wifi_enabled: dbus::take(&mut manager, "WirelessEnabled").unwrap_or(false),
        connection,
    })
}
