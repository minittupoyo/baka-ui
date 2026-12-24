mod hyprland;
mod niri;

use std::{
    env,
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use anyhow::Result;
use gpui::{App, Context, DisplayId};
use uuid::Uuid;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    pub id: i64,
    pub label: String,
    pub output: String,
    /// 出力上で表示中
    pub active: bool,
    pub windows: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toplevel {
    pub id: String,
    pub app_id: String,
    pub title: String,
    pub focused: bool,
    /// 小さいほど最近フォーカスされた
    pub recency: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub workspaces: Vec<Workspace>,
    pub windows: Vec<Toplevel>,
    pub focused_output: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Action {
    FocusWorkspace(i64),
    FocusWindow(String),
    CloseWindow(String),
    Exit,
}

trait Backend: Send + Sync {
    fn snapshot(&self) -> Result<Snapshot>;
    /// 切断されるまで、状態が変わるたびにchangedを呼ぶ
    fn watch(&self, changed: &dyn Fn()) -> Result<()>;
    fn run(&self, action: Action) -> Result<()>;
}

pub struct Compositor {
    pub state: Snapshot,
    backend: Option<Arc<dyn Backend>>,
}

impl Compositor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let backend = detect();
        match &backend {
            Some(backend) => {
                let updates = spawn_watcher(backend.clone());
                cx.spawn(async move |this, cx| {
                    while let Ok(state) = updates.recv().await {
                        let updated = this.update(cx, |this, cx| {
                            if this.state != state {
                                this.state = state;
                                cx.notify();
                            }
                        });
                        if updated.is_err() {
                            break;
                        }
                    }
                })
                .detach();
            }
            None => log::warn!("no supported compositor found (Hyprland, niri)"),
        }
        Self {
            state: Snapshot::default(),
            backend,
        }
    }

    pub fn run(&self, action: Action, cx: &App) {
        let Some(backend) = self.backend.clone() else {
            return;
        };
        cx.background_executor()
            .spawn(async move {
                if let Err(error) = backend.run(action.clone()) {
                    log::error!("{action:?} failed: {error:#}");
                }
            })
            .detach();
    }

    pub fn focused_display(&self, cx: &App) -> Option<DisplayId> {
        let uuid = output_uuid(self.state.focused_output.as_deref()?);
        cx.displays()
            .into_iter()
            .find(|display| display.uuid().is_ok_and(|id| id == uuid))
            .map(|display| display.id())
    }

    pub fn workspaces_on(&self, display: Option<Uuid>) -> Vec<Workspace> {
        self.state
            .workspaces
            .iter()
            .filter(|workspace| Some(output_uuid(&workspace.output)) == display)
            .cloned()
            .collect()
    }
}

/// GPUIのWaylandDisplay::uuidと同じ計算
fn output_uuid(name: &str) -> Uuid {
    Uuid::new_v5(&Uuid::NAMESPACE_DNS, name.as_bytes())
}

fn detect() -> Option<Arc<dyn Backend>> {
    let hyprland = hyprland::Hyprland::from_env();
    let niri = niri::Niri::from_env();
    // 入れ子で起動すると親の環境変数も残るため、表示先のソケット名で見分ける
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_default();
    match (hyprland, niri) {
        (Some(_), Some(niri)) if niri.serves(&display) => Some(Arc::new(niri)),
        (Some(hyprland), _) => Some(Arc::new(hyprland)),
        (None, Some(niri)) => Some(Arc::new(niri)),
        (None, None) => None,
    }
}

fn spawn_watcher(backend: Arc<dyn Backend>) -> async_channel::Receiver<Snapshot> {
    let (changed, changes) = mpsc::channel();
    let (updates, receiver) = async_channel::unbounded();

    let watcher = backend.clone();
    thread::spawn(move || {
        loop {
            // 接続直後にも取り直し、切断中の変化を拾う
            if changed.send(()).is_err() {
                return;
            }
            if let Err(error) = watcher.watch(&|| _ = changed.send(())) {
                log::warn!("compositor event stream: {error:#}");
            }
            thread::sleep(Duration::from_secs(1));
        }
    });

    thread::spawn(move || {
        while changes.recv().is_ok() {
            // 連続するイベントをまとめる
            thread::sleep(Duration::from_millis(15));
            while changes.try_recv().is_ok() {}
            match backend.snapshot() {
                Ok(state) => {
                    if updates.send_blocking(state).is_err() {
                        return;
                    }
                }
                Err(error) => log::warn!("compositor state: {error:#}"),
            }
        }
    });

    receiver
}
