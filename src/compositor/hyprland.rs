use std::{
    env,
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
};

use anyhow::{Result, bail};
use serde::{Deserialize, de::DeserializeOwned};

use super::{Action, Backend, Snapshot, Toplevel, Workspace};

pub struct Hyprland {
    directory: PathBuf,
}

#[derive(Deserialize)]
struct WorkspaceRef {
    id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMonitor {
    name: String,
    focused: bool,
    active_workspace: WorkspaceRef,
}

#[derive(Deserialize)]
struct RawWorkspace {
    id: i64,
    name: String,
    monitor: Option<String>,
    windows: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawClient {
    address: String,
    mapped: bool,
    class: String,
    title: String,
    #[serde(rename = "focusHistoryID")]
    focus_history_id: i64,
}

#[derive(Default, Deserialize)]
struct RawActive {
    address: Option<String>,
}

impl Hyprland {
    pub fn from_env() -> Option<Self> {
        let signature = env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        let runtime = env::var_os("XDG_RUNTIME_DIR")?;
        let directory = PathBuf::from(runtime).join("hypr").join(signature);
        directory.exists().then_some(Self { directory })
    }

    fn request(&self, command: &str) -> Result<String> {
        let mut socket = UnixStream::connect(self.directory.join(".socket.sock"))?;
        socket.write_all(command.as_bytes())?;
        let mut response = String::new();
        socket.read_to_string(&mut response)?;
        Ok(response)
    }

    fn query<T: DeserializeOwned>(&self, command: &str) -> Result<T> {
        Ok(serde_json::from_str(&self.request(command)?)?)
    }

    /// Lua設定と従来の設定ではdispatchの構文が異なる
    fn dispatch(&self, lua: &str, legacy: &str) -> Result<()> {
        let first = self.request(&format!("/dispatch {lua}"))?;
        if first.trim() == "ok" {
            return Ok(());
        }
        let second = self.request(&format!("/dispatch {legacy}"))?;
        if second.trim() != "ok" {
            bail!("{} / {}", first.trim(), second.trim());
        }
        Ok(())
    }
}

impl Backend for Hyprland {
    fn snapshot(&self) -> Result<Snapshot> {
        let monitors: Vec<RawMonitor> = self.query("j/monitors")?;
        let mut workspaces: Vec<RawWorkspace> = self.query("j/workspaces")?;
        let clients: Vec<RawClient> = self.query("j/clients")?;
        let active: RawActive = self.query("j/activewindow")?;

        // 負のIDは名前付きと特殊ワークスペース
        workspaces.retain(|workspace| !workspace.name.starts_with("special"));
        workspaces.sort_by_key(|workspace| (workspace.id < 0, workspace.id.abs()));

        Ok(Snapshot {
            workspaces: workspaces
                .into_iter()
                .map(|workspace| Workspace {
                    id: workspace.id,
                    active: monitors
                        .iter()
                        .any(|monitor| monitor.active_workspace.id == workspace.id),
                    label: workspace.name,
                    output: workspace.monitor.unwrap_or_default(),
                    windows: workspace.windows,
                })
                .collect(),
            windows: clients
                .into_iter()
                .filter(|client| client.mapped)
                .map(|client| Toplevel {
                    focused: active.address.as_ref() == Some(&client.address),
                    id: client.address,
                    app_id: client.class,
                    title: client.title,
                    recency: client.focus_history_id,
                })
                .collect(),
            focused_output: monitors
                .into_iter()
                .find(|monitor| monitor.focused)
                .map(|monitor| monitor.name),
        })
    }

    fn watch(&self, changed: &dyn Fn()) -> Result<()> {
        let socket = UnixStream::connect(self.directory.join(".socket2.sock"))?;
        for line in BufReader::new(socket).split(b'\n') {
            let line = line?;
            let event = line.split(|byte| *byte == b'>').next().unwrap_or_default();
            if is_relevant(event) {
                changed();
            }
        }
        bail!("disconnected")
    }

    fn run(&self, action: Action) -> Result<()> {
        match action {
            Action::FocusWorkspace(id) => self.dispatch(
                &format!("hl.dsp.focus({{ workspace = {id} }})"),
                &format!("workspace {id}"),
            ),
            Action::FocusWindow(address) => self.dispatch(
                &format!("hl.dsp.focus({{ window = \"address:{address}\" }})"),
                &format!("focuswindow address:{address}"),
            ),
            Action::CloseWindow(address) => self.dispatch(
                &format!("hl.dsp.window.close({{ window = \"address:{address}\" }})"),
                &format!("closewindow address:{address}"),
            ),
            Action::Exit => self.dispatch("hl.dsp.exit()", "exit"),
        }
    }
}

fn is_relevant(event: &[u8]) -> bool {
    [
        b"workspace".as_slice(),
        b"moveworkspace",
        b"createworkspace",
        b"destroyworkspace",
        b"renameworkspace",
        b"activewindow",
        b"focusedmon",
        b"monitor",
        b"openwindow",
        b"closewindow",
        b"movewindow",
        b"windowtitle",
    ]
    .iter()
    .any(|name| event.starts_with(name))
}
