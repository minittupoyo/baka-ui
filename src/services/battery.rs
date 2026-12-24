use std::{fs, path::Path, time::Duration};

use gpui::Context;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Charge {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Default)]
pub struct Battery {
    pub charge: Option<Charge>,
}

impl Battery {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                let charge = read(Path::new("/sys/class/power_supply"));
                let updated = this.update(cx, |this, cx| {
                    if this.charge != charge {
                        this.charge = charge;
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
            }
        })
        .detach();
        Self::default()
    }
}

fn read(root: &Path) -> Option<Charge> {
    fs::read_dir(root).ok()?.flatten().find_map(|entry| {
        let attribute = |name| {
            fs::read_to_string(entry.path().join(name))
                .map(|value| value.trim().to_owned())
                .ok()
        };
        // scopeがDeviceのものはマウスなどの周辺機器
        if attribute("type")? != "Battery" || attribute("scope").as_deref() == Some("Device") {
            return None;
        }
        Some(Charge {
            percent: attribute("capacity")?.parse().ok()?,
            charging: matches!(attribute("status")?.as_str(), "Charging" | "Full"),
        })
    })
}
