use anyhow::Result;
use gpui::Context;
use zbus::{Connection, fdo::ManagedObjects};

use super::dbus::{self, Changes, Variant, signals};

const SERVICE: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// アダプタのオブジェクトパス
    pub adapter: Option<String>,
    pub powered: bool,
    pub connected: Vec<String>,
}

#[derive(Default)]
pub struct Bluetooth {
    pub status: Status,
}

impl Bluetooth {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let result: Result<()> = async {
                let bus = Connection::system().await?;
                let mut changes = Changes::new(&bus, [signals(Some(SERVICE)).build()?]).await?;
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
                log::warn!("bluetooth: {error:#}");
            }
        })
        .detach();
        Self::default()
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let Some(adapter) = self.status.adapter.clone() else {
            return;
        };
        let powered = !self.status.powered;
        self.status.powered = powered;
        cx.notify();
        cx.spawn(async move |_, _| {
            let result: Result<()> = async {
                let bus = Connection::system().await?;
                dbus::set_property(
                    &bus,
                    SERVICE,
                    &adapter,
                    ADAPTER,
                    "Powered",
                    Variant::from(powered),
                )
                .await
            }
            .await;
            if let Err(error) = result {
                log::error!("failed to toggle Bluetooth: {error:#}");
            }
        })
        .detach();
    }
}

async fn read(bus: &Connection) -> Result<Status> {
    let reply = bus
        .call_method(
            Some(SERVICE),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .await?;
    let objects: ManagedObjects = reply.body().deserialize()?;

    let mut status = Status::default();
    for (path, interfaces) in objects {
        for (interface, mut properties) in interfaces {
            match interface.as_str() {
                ADAPTER if status.adapter.is_none() => {
                    status.adapter = Some(path.to_string());
                    status.powered = dbus::take(&mut properties, "Powered").unwrap_or(false);
                }
                DEVICE if dbus::take(&mut properties, "Connected") == Some(true) => {
                    status
                        .connected
                        .extend(dbus::take::<String>(&mut properties, "Alias"));
                }
                _ => {}
            }
        }
    }
    status.connected.sort();
    Ok(status)
}
