use anyhow::Result;
use gpui::App;
use zbus::Connection;

use super::{Services, apps::spawn};
use crate::{compositor, config::config};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Lock,
    Suspend,
    Logout,
    Reboot,
    Shutdown,
}

impl Power {
    /// 作業中の内容を失うおそれがある
    pub fn is_destructive(self) -> bool {
        matches!(self, Self::Logout | Self::Reboot | Self::Shutdown)
    }

    pub fn run(self, cx: &App) {
        let (path, interface, method) = match self {
            Self::Logout => {
                let compositor = Services::get(cx).compositor;
                compositor.read(cx).run(compositor::Action::Exit, cx);
                return;
            }
            Self::Lock => {
                if let Some(command) = &config(cx).lock_command {
                    spawn(vec!["sh".into(), "-c".into(), command.clone()], None);
                    return;
                }
                ("session/auto", "Session", "Lock")
            }
            Self::Suspend => ("", "Manager", "Suspend"),
            Self::Reboot => ("", "Manager", "Reboot"),
            Self::Shutdown => ("", "Manager", "PowerOff"),
        };
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = call(path, interface, method).await {
                    log::error!("{method}: {error:#}");
                }
            })
            .detach();
    }
}

async fn call(path: &str, interface: &str, method: &str) -> Result<()> {
    let bus = Connection::system().await?;
    let path = format!("/org/freedesktop/login1/{path}");
    let path = path.trim_end_matches('/');
    let interface = format!("org.freedesktop.login1.{interface}");
    let destination = Some("org.freedesktop.login1");
    if method == "Lock" {
        bus.call_method(destination, path, Some(interface.as_str()), method, &())
            .await?;
    } else {
        bus.call_method(
            destination,
            path,
            Some(interface.as_str()),
            method,
            &(true,),
        )
        .await?;
    }
    Ok(())
}
