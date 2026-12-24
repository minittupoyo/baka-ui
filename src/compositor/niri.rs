use std::{
    collections::HashMap,
    env,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
};

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Action, Backend, Snapshot, Toplevel, Workspace};

pub struct Niri {
    socket: PathBuf,
}

#[derive(Deserialize)]
struct RawWorkspace {
    id: i64,
    idx: u32,
    name: Option<String>,
    output: Option<String>,
    is_active: bool,
}

#[derive(Deserialize)]
struct RawWindow {
    id: u64,
    title: Option<String>,
    app_id: Option<String>,
    workspace_id: Option<i64>,
    is_focused: bool,
    focus_timestamp: Option<Timestamp>,
}

#[derive(Deserialize)]
struct Timestamp {
    secs: i64,
    nanos: i64,
}

#[derive(Deserialize)]
struct RawOutput {
    name: String,
}

impl Niri {
    pub fn from_env() -> Option<Self> {
        let socket = PathBuf::from(env::var_os("NIRI_SOCKET")?);
        socket.exists().then_some(Self { socket })
    }

    /// ソケット名は`niri.<WAYLAND_DISPLAY>.<pid>.sock`
    pub fn serves(&self, display: &str) -> bool {
        self.socket
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(&format!("niri.{display}.")))
    }

    fn connect(&self, request: &Value) -> Result<(BufReader<UnixStream>, Value)> {
        let mut socket = UnixStream::connect(&self.socket)?;
        socket.write_all(format!("{request}\n").as_bytes())?;
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let mut reply: Value = serde_json::from_str(&line)?;
        if let Some(error) = reply.get("Err") {
            bail!("{error}");
        }
        Ok((reader, reply["Ok"].take()))
    }

    fn query(&self, name: &str) -> Result<Value> {
        let (_, mut reply) = self.connect(&json!(name))?;
        reply
            .get_mut(name)
            .map(Value::take)
            .with_context(|| format!("unexpected reply to {name}"))
    }
}

impl Backend for Niri {
    fn snapshot(&self) -> Result<Snapshot> {
        let mut workspaces: Vec<RawWorkspace> = serde_json::from_value(self.query("Workspaces")?)?;
        let windows: Vec<RawWindow> = serde_json::from_value(self.query("Windows")?)?;
        let output: Option<RawOutput> = serde_json::from_value(self.query("FocusedOutput")?)?;

        workspaces.sort_by_key(|workspace| workspace.idx);
        let mut counts = HashMap::<i64, usize>::new();
        for id in windows.iter().filter_map(|window| window.workspace_id) {
            *counts.entry(id).or_default() += 1;
        }

        Ok(Snapshot {
            workspaces: workspaces
                .into_iter()
                .map(|workspace| Workspace {
                    id: workspace.id,
                    label: workspace.name.unwrap_or_else(|| workspace.idx.to_string()),
                    output: workspace.output.unwrap_or_default(),
                    active: workspace.is_active,
                    windows: counts.get(&workspace.id).copied().unwrap_or(0),
                })
                .collect(),
            windows: windows
                .into_iter()
                .map(|window| Toplevel {
                    id: window.id.to_string(),
                    app_id: window.app_id.unwrap_or_default(),
                    title: window.title.unwrap_or_default(),
                    focused: window.is_focused,
                    recency: window
                        .focus_timestamp
                        .map_or(0, |time| -(time.secs * 1000 + time.nanos / 1_000_000)),
                })
                .collect(),
            focused_output: output.map(|output| output.name),
        })
    }

    fn watch(&self, changed: &dyn Fn()) -> Result<()> {
        let (reader, _) = self.connect(&json!("EventStream"))?;
        for line in reader.lines() {
            let line = line?;
            // 頻度が高く、表示に影響しないイベントは無視する
            if !["{\"WindowLayoutsChanged", "{\"Cast", "{\"Keyboard"]
                .iter()
                .any(|prefix| line.starts_with(prefix))
            {
                changed();
            }
        }
        bail!("disconnected")
    }

    fn run(&self, action: Action) -> Result<()> {
        let action = match action {
            Action::FocusWorkspace(id) => json!({"FocusWorkspace": {"reference": {"Id": id}}}),
            Action::FocusWindow(id) => json!({"FocusWindow": {"id": id.parse::<u64>()?}}),
            Action::CloseWindow(id) => json!({"CloseWindow": {"id": id.parse::<u64>()?}}),
            Action::Exit => json!({"Quit": {"skip_confirmation": true}}),
        };
        self.connect(&json!({"Action": action})).map(drop)
    }
}
