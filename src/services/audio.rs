use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    os::unix::process::CommandExt as _,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use gpui::Context;
use serde::{Deserialize, de::DeserializeOwned};

use super::command;

const SINK: &str = "@DEFAULT_AUDIO_SINK@";
const SOURCE: &str = "@DEFAULT_AUDIO_SOURCE@";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Output,
    Input,
    Stream(u32),
}

impl Target {
    fn set_volume(self, volume: f32) -> (&'static str, Vec<String>) {
        match self {
            Self::Output => wpctl("set-volume", SINK, format!("{volume:.2}")),
            Self::Input => wpctl("set-volume", SOURCE, format!("{volume:.2}")),
            Self::Stream(id) => (
                "pactl",
                vec![
                    "set-sink-input-volume".into(),
                    id.to_string(),
                    format!("{:.0}%", volume * 100.),
                ],
            ),
        }
    }

    fn set_mute(self, muted: bool) -> (&'static str, Vec<String>) {
        let value = if muted { "1" } else { "0" }.to_string();
        match self {
            Self::Output => wpctl("set-mute", SINK, value),
            Self::Input => wpctl("set-mute", SOURCE, value),
            Self::Stream(id) => (
                "pactl",
                vec!["set-sink-input-mute".into(), id.to_string(), value],
            ),
        }
    }
}

fn wpctl(action: &str, node: &str, value: String) -> (&'static str, Vec<String>) {
    ("wpctl", vec![action.into(), node.into(), value])
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Port {
    Speaker,
    Headphones,
    Monitor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Output,
    Input,
}

impl Direction {
    fn kind(self) -> &'static str {
        match self {
            Self::Output => "sink",
            Self::Input => "source",
        }
    }

    fn owns(self, port: &str) -> bool {
        match self {
            Self::Output => port.contains("output") || port.starts_with("[Out]"),
            Self::Input => port.contains("input") || port.starts_with("[In]"),
        }
    }

    /// プロファイル名のうち反対方向の部分
    fn other_half(self, profile: &str) -> Option<&str> {
        let prefix = match self {
            Self::Output => "input:",
            Self::Input => "output:",
        };
        profile.split('+').find(|half| half.starts_with(prefix))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Node(String),
    /// 今は使われていない端子
    Port {
        card: String,
        port: String,
        /// 切り替えが必要なプロファイル
        profile: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub route: Route,
    pub title: String,
    pub detail: String,
    pub port: Port,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub binary: String,
    pub level: Level,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub name: String,
    pub title: String,
    pub active: String,
    pub profiles: Vec<Profile>,
}

/// サウンドパネルだけが使う一覧
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mixer {
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
    pub streams: Vec<Stream>,
    pub cards: Vec<Card>,
}

pub struct Audio {
    pub output: Option<Level>,
    pub input: Option<Level>,
    pub mixer: Mixer,
    /// サウンドパネルが開いている間だけ一覧を取得する
    mixing: bool,
    pending: Vec<(Target, f32)>,
    applying: bool,
    switching: bool,
    changes: async_channel::Sender<()>,
}

impl Audio {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (sender, changes) = async_channel::unbounded();
        watch(sender.clone());
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(mixing) = this.update(cx, |this, _| this.mixing) else {
                    break;
                };
                let (output, input, mixer) = cx
                    .background_executor()
                    .spawn(async move {
                        let mixer = mixing.then(|| {
                            mixer().unwrap_or_else(|error| {
                                log::warn!("audio devices: {error:#}");
                                Mixer::default()
                            })
                        });
                        (level(SINK), level(SOURCE), mixer)
                    })
                    .await;
                let updated = this.update(cx, |this, cx| {
                    if this.applying || this.switching {
                        return;
                    }
                    let mixer = mixer.unwrap_or_else(|| this.mixer.clone());
                    if (this.output, this.input) != (output, input) || this.mixer != mixer {
                        (this.output, this.input, this.mixer) = (output, input, mixer);
                        cx.notify();
                    }
                });
                if updated.is_err() || changes.recv().await.is_err() {
                    break;
                }
                while changes.try_recv().is_ok() {}
            }
        })
        .detach();
        Self {
            output: None,
            input: None,
            mixer: Mixer::default(),
            mixing: false,
            pending: Vec::new(),
            applying: false,
            switching: false,
            changes: sender,
        }
    }

    pub fn set_mixing(&mut self, mixing: bool) {
        self.mixing = mixing;
        if mixing {
            self.reload();
        }
    }

    fn reload(&self) {
        self.changes.try_send(()).ok();
    }

    fn level_mut(&mut self, target: Target) -> Option<&mut Level> {
        match target {
            Target::Output => self.output.as_mut(),
            Target::Input => self.input.as_mut(),
            Target::Stream(id) => {
                let stream = self.mixer.streams.iter_mut().find(|stream| stream.id == id);
                stream.map(|stream| &mut stream.level)
            }
        }
    }

    pub fn set_volume(&mut self, target: Target, volume: f32, cx: &mut Context<Self>) {
        let Some(level) = self.level_mut(target) else {
            return;
        };
        level.volume = volume;
        let unmute = std::mem::take(&mut level.muted);
        cx.notify();
        if unmute {
            spawn(target.set_mute(false), cx);
        }
        // 適用中に届いた値は最新だけを使う
        self.pending.retain(|(pending, _)| *pending != target);
        self.pending.push((target, volume));
        if self.applying {
            return;
        }
        self.applying = true;
        cx.spawn(async move |this, cx| {
            while let Ok(Some((target, volume))) = this.update(cx, |this, _| {
                let next = this.pending.pop();
                this.applying = next.is_some();
                if next.is_none() {
                    // 適用中に無視した変化を拾い直す
                    this.reload();
                }
                next
            }) {
                run(cx, target.set_volume(volume)).await;
            }
        })
        .detach();
    }

    pub fn toggle_mute(&mut self, target: Target, cx: &mut Context<Self>) {
        if let Some(level) = self.level_mut(target) {
            level.muted = !level.muted;
            let muted = level.muted;
            cx.notify();
            spawn(target.set_mute(muted), cx);
        }
    }

    pub fn select(&mut self, direction: Direction, id: &str, cx: &mut Context<Self>) {
        if self.switching {
            return;
        }
        let devices = match direction {
            Direction::Output => &mut self.mixer.outputs,
            Direction::Input => &mut self.mixer.inputs,
        };
        let Some(route) = devices
            .iter()
            .find(|device| device.id == id && !device.default)
            .map(|device| device.route.clone())
        else {
            return;
        };
        for device in devices {
            device.default = device.id == id;
        }
        self.switch(move || activate(direction, &route), cx);
    }

    pub fn set_profile(&mut self, card: &str, profile: &str, cx: &mut Context<Self>) {
        if self.switching {
            return;
        }
        let cards = &mut self.mixer.cards;
        if let Some(card) = cards.iter_mut().find(|item| item.name == card) {
            card.active = profile.into();
        }
        let (card, profile) = (card.to_string(), profile.to_string());
        self.switch(
            move || command("pactl", &["set-card-profile", &card, &profile]).map(drop),
            cx,
        );
    }

    fn switch(
        &mut self,
        work: impl FnOnce() -> Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.switching = true;
        cx.notify();
        let work = cx.background_executor().spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            if let Err(error) = work.await {
                log::error!("failed to switch audio device: {error:#}");
            }
            this.update(cx, |this, _| {
                this.switching = false;
                this.reload();
            })
            .ok();
        })
        .detach();
    }
}

fn activate(direction: Direction, route: &Route) -> Result<()> {
    let kind = direction.kind();
    let set_default =
        |name: &str| command("pactl", &[&format!("set-default-{kind}"), name]).map(drop);
    let (card, port, profile) = match route {
        Route::Node(name) => return set_default(name),
        Route::Port {
            card,
            port,
            profile,
        } => (card, port, profile),
    };
    if let Some(profile) = profile {
        command("pactl", &["set-card-profile", card, profile])?;
    }
    // プロファイルを変えると、ノードは少し遅れて作り直される
    for _ in 0..40 {
        let nodes: Vec<RawDevice> = pactl(&["list", &format!("{kind}s")])?;
        let node = nodes.iter().find(|node| {
            node.properties.get("device.name") == Some(card)
                && node.ports.iter().any(|item| item.name == *port)
        });
        if let Some(node) = node {
            if node.active_port.as_ref() != Some(port) {
                command("pactl", &[&format!("set-{kind}-port"), &node.name, port])?;
            }
            return set_default(&node.name);
        }
        thread::sleep(Duration::from_millis(50));
    }
    bail!("{port} did not appear on {card}")
}

/// 失敗したときも実際の状態に戻るよう、終わったら読み直す
fn spawn(command: (&'static str, Vec<String>), cx: &mut Context<Audio>) {
    cx.spawn(async move |this, cx| {
        run(cx, command).await;
        this.update(cx, |this, _| this.reload()).ok();
    })
    .detach();
}

async fn run(cx: &gpui::AsyncApp, (program, arguments): (&'static str, Vec<String>)) {
    cx.background_executor()
        .spawn(async move {
            let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
            if let Err(error) = command(program, &arguments) {
                log::error!("{error:#}");
            }
        })
        .await;
}

#[derive(Deserialize)]
struct RawInfo {
    default_sink_name: String,
    default_source_name: String,
}

#[derive(Deserialize)]
struct RawPort {
    name: String,
    description: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    availability: String,
}

#[derive(Deserialize)]
struct RawDevice {
    name: String,
    description: String,
    active_port: Option<String>,
    #[serde(default)]
    ports: Vec<RawPort>,
    #[serde(default)]
    properties: HashMap<String, String>,
}

#[derive(Deserialize)]
struct RawProfile {
    description: String,
    priority: u32,
    available: bool,
}

#[derive(Deserialize)]
struct RawCardPort {
    description: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    availability: String,
    #[serde(default)]
    properties: HashMap<String, String>,
    #[serde(default)]
    profiles: Vec<String>,
}

#[derive(Deserialize)]
struct RawCard {
    name: String,
    active_profile: String,
    #[serde(default)]
    properties: HashMap<String, String>,
    profiles: HashMap<String, RawProfile>,
    #[serde(default)]
    ports: HashMap<String, RawCardPort>,
}

#[derive(Deserialize)]
struct RawVolume {
    value: f32,
}

#[derive(Deserialize)]
struct RawStream {
    index: u32,
    mute: bool,
    #[serde(default)]
    volume: HashMap<String, RawVolume>,
    #[serde(default)]
    properties: HashMap<String, String>,
}

fn pactl<T: DeserializeOwned>(arguments: &[&str]) -> Result<T> {
    let arguments = [&["-f", "json"], arguments].concat();
    let text = command("pactl", &arguments)?;
    serde_json::from_str(&text).with_context(|| arguments.join(" "))
}

fn mixer() -> Result<Mixer> {
    let info: RawInfo = pactl(&["info"])?;
    let outputs: Vec<RawDevice> = pactl(&["list", "sinks"])?;
    let inputs: Vec<RawDevice> = pactl(&["list", "sources"])?;
    let streams: Vec<RawStream> = pactl(&["list", "sink-inputs"])?;
    let cards: Vec<RawCard> = pactl(&["list", "cards"])?;
    Ok(Mixer {
        outputs: devices(Direction::Output, outputs, &cards, &info.default_sink_name),
        inputs: devices(Direction::Input, inputs, &cards, &info.default_source_name),
        streams: streams.into_iter().map(RawStream::parse).collect(),
        cards: cards.into_iter().filter_map(RawCard::parse).collect(),
    })
}

fn devices(
    direction: Direction,
    nodes: Vec<RawDevice>,
    cards: &[RawCard],
    default: &str,
) -> Vec<Device> {
    let mut devices: Vec<Device> = cards
        .iter()
        .flat_map(|card| card.idle_ports(direction, &nodes))
        .collect();
    devices.extend(nodes.into_iter().filter_map(|node| node.parse(default)));
    // 切り替えても並びが変わらないようにする
    devices.sort_by(|a, b| (&a.title, &a.detail).cmp(&(&b.title, &b.detail)));
    devices
}

fn port_kind(kind: &str) -> Port {
    match kind {
        "HDMI" => Port::Monitor,
        "Headphones" | "Headset" | "Handsfree" | "Earpiece" => Port::Headphones,
        _ => Port::Speaker,
    }
}

/// PipeWireが付ける英語の説明を訳す。知らない語はそのまま残す
fn translate(text: &str) -> String {
    let mut result = String::new();
    let mut glued = true;
    for word in text.split_whitespace() {
        let translated = match word {
            "Analog" => Some("アナログ"),
            "Digital" => Some("デジタル"),
            "Stereo" => Some("ステレオ"),
            "Mono" => Some("モノラル"),
            "Surround" => Some("サラウンド"),
            "Output" | "Out" => Some("出力"),
            "Input" | "In" => Some("入力"),
            "Duplex" => Some("入出力"),
            "Line" => Some("ライン"),
            "Front" => Some("フロント"),
            "Rear" => Some("リア"),
            "Microphone" => Some("マイク"),
            "Headphones" => Some("ヘッドホン"),
            "Headset" => Some("ヘッドセット"),
            "Speaker" | "Speakers" => Some("スピーカー"),
            "Off" => Some("オフ"),
            "(IEC958)" => Some("(S/PDIF)"),
            _ => None,
        };
        if !glued && translated.is_none() {
            result.push(' ');
        }
        glued = translated.is_some();
        result.push_str(translated.unwrap_or(word));
    }
    result
}

impl RawCard {
    fn title(&self) -> &str {
        self.properties
            .get("device.description")
            .unwrap_or(&self.name)
    }

    /// つながっているが、今は使われていない端子
    fn idle_ports(&self, direction: Direction, nodes: &[RawDevice]) -> Vec<Device> {
        let used = |port: &String| {
            nodes.iter().any(|node| {
                node.properties.get("device.name") == Some(&self.name)
                    && node.active_port.as_ref() == Some(port)
            })
        };
        self.ports
            .iter()
            .filter(|(name, port)| {
                direction.owns(name) && port.availability != "not available" && !used(name)
            })
            .filter_map(|(name, port)| {
                let profile = if port.profiles.contains(&self.active_profile) {
                    None
                } else {
                    Some(self.profile_for(direction, port)?)
                };
                let title = port.properties.get("device.product.name");
                Some(Device {
                    id: format!("{}/{name}", self.name),
                    route: Route::Port {
                        card: self.name.clone(),
                        port: name.clone(),
                        profile,
                    },
                    title: title.map_or(self.title(), String::as_str).into(),
                    detail: translate(&port.description),
                    port: port_kind(&port.kind),
                    default: false,
                })
            })
            .collect()
    }

    /// 反対方向の設定を保てるものを優先する
    fn profile_for(&self, direction: Direction, port: &RawCardPort) -> Option<String> {
        let other = direction.other_half(&self.active_profile);
        port.profiles
            .iter()
            .filter_map(|name| Some((name, self.profiles.get(name)?)))
            .filter(|(_, profile)| profile.available)
            .max_by_key(|(name, profile)| (direction.other_half(name) == other, profile.priority))
            .map(|(name, _)| name.clone())
    }

    /// 選べるモードが1つしかないカードは除く
    fn parse(self) -> Option<Card> {
        let title = self.title().to_string();
        let mut profiles: Vec<_> = self
            .profiles
            .into_iter()
            .filter(|(name, profile)| profile.available || *name == self.active_profile)
            .collect();
        profiles.sort_by(|(a, x), (b, y)| y.priority.cmp(&x.priority).then(a.cmp(b)));
        (profiles.len() > 1).then(|| Card {
            name: self.name,
            title,
            active: self.active_profile,
            profiles: profiles
                .into_iter()
                .map(|(name, profile)| Profile {
                    name,
                    label: translate(&profile.description),
                })
                .collect(),
        })
    }
}

impl RawDevice {
    /// 出力の録音用モニターと、何もつながっていない端子は除く
    fn parse(self, default: &str) -> Option<Device> {
        let property = |name: &str| self.properties.get(name).map(String::as_str);
        let default = self.name == default;
        let port = self
            .ports
            .iter()
            .find(|port| Some(&port.name) == self.active_port.as_ref());
        let unplugged = port.is_some_and(|port| port.availability == "not available");
        if property("device.class") == Some("monitor") || (unplugged && !default) {
            return None;
        }
        // HDMIなどは末尾の[]に接続先の製品名が入る
        let product = self
            .description
            .strip_suffix(']')
            .and_then(|text| text.rsplit_once('['))
            .map(|(_, product)| product);
        let title = product
            .or(property("device.description"))
            .unwrap_or(&self.description);
        let kind = port.map_or("", |port| &port.kind);
        Some(Device {
            title: title.into(),
            detail: port
                .map(|port| translate(&port.description))
                .unwrap_or_default(),
            port: port_kind(kind),
            default,
            id: self.name.clone(),
            route: Route::Node(self.name),
        })
    }
}

impl RawStream {
    fn parse(self) -> Stream {
        let property = |name: &str| self.properties.get(name).cloned().unwrap_or_default();
        let app = property("application.name");
        // `PipeWire ALSA [アプリ名]`
        let app = app
            .strip_prefix("PipeWire ALSA [")
            .and_then(|app| app.strip_suffix(']'))
            .unwrap_or(&app)
            .to_string();
        let volume = self
            .volume
            .values()
            .map(|channel| channel.value / 65536.)
            .fold(0., f32::max);
        Stream {
            id: self.index,
            app,
            title: property("media.name"),
            binary: property("application.process.binary"),
            level: Level {
                volume,
                muted: self.mute,
            },
        }
    }
}

fn level(node: &str) -> Option<Level> {
    parse(&command("wpctl", &["get-volume", node]).ok()?)
}

/// `Volume: 0.45 [MUTED]`
fn parse(text: &str) -> Option<Level> {
    Some(Level {
        volume: text.split_whitespace().nth(1)?.parse().ok()?,
        muted: text.contains("[MUTED]"),
    })
}

fn watch(sender: async_channel::Sender<()>) {
    thread::spawn(move || {
        loop {
            let mut command = Command::new("pactl");
            command
                .arg("subscribe")
                .env("LC_ALL", "C")
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            // シェルの終了後に残らないようにする
            // SAFETY: prctlはasync-signal-safe
            unsafe {
                command.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    Ok(())
                });
            }
            if let Ok(mut child) = command.spawn() {
                let stdout = child.stdout.take().expect("piped stdout");
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    // クライアントの接続はwpctl自身でも起きるので見ない
                    let relevant = [
                        " on sink ",
                        " on source ",
                        " on server",
                        " on sink-input ",
                        " on card ",
                    ]
                    .iter()
                    .any(|kind| line.contains(kind));
                    if relevant && sender.send_blocking(()).is_err() {
                        _ = child.kill();
                        return;
                    }
                }
                _ = child.wait();
            }
            thread::sleep(Duration::from_secs(3));
            if sender.send_blocking(()).is_err() {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpctl_output() {
        assert_eq!(
            parse("Volume: 0.45\n"),
            Some(Level {
                volume: 0.45,
                muted: false
            })
        );
        assert!(parse("Volume: 1.00 [MUTED]\n").unwrap().muted);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn names_devices_and_skips_unusable_ones() {
        let device = |text: &str| serde_json::from_str::<RawDevice>(text).unwrap().parse("a");
        let hdmi = device(
            r#"{"name":"a","description":"GB203 Digital Stereo (HDMI) [PHL24]","active_port":"p",
            "ports":[{"name":"p","description":"HDMI / DisplayPort","type":"HDMI",
            "availability":"available"}],"properties":{"device.description":"GB203"}}"#,
        )
        .unwrap();
        assert_eq!(hdmi.title, "PHL24");
        assert_eq!(hdmi.detail, "HDMI / DisplayPort");
        assert_eq!(hdmi.port, Port::Monitor);
        assert!(hdmi.default);

        let monitor = r#"{"name":"b","description":"Monitor","active_port":null,
            "properties":{"device.class":"monitor"}}"#;
        assert_eq!(device(monitor), None);
        let unplugged = r#"{"name":"c","description":"C","active_port":"p","ports":[
            {"name":"p","description":"P","availability":"not available"}]}"#;
        assert_eq!(device(unplugged), None);
    }

    #[test]
    fn offers_idle_ports_and_keeps_the_other_direction() {
        let card = |active: &str| -> RawCard {
            serde_json::from_value(serde_json::json!({
                "name": "card",
                "active_profile": active,
                "properties": {"device.description": "Built-in Audio"},
                "profiles": {
                    "off": {"description": "Off", "priority": 0, "available": true},
                    "output:analog+input:analog":
                        {"description": "Analog Stereo Duplex", "priority": 65, "available": true},
                    "output:analog":
                        {"description": "Analog Stereo Output", "priority": 60, "available": true},
                    "output:digital+input:analog":
                        {"description": "D", "priority": 55, "available": true},
                    "output:digital": {"description": "D", "priority": 50, "available": true},
                },
                "ports": {
                    "analog-output-lineout": {
                        "description": "Line Out",
                        "availability": "available",
                        "profiles": ["output:analog", "output:analog+input:analog"],
                    },
                    "analog-output-headphones": {
                        "description": "Headphones",
                        "availability": "not available",
                        "profiles": ["output:analog"],
                    },
                },
            }))
            .unwrap()
        };
        let route = |active: &str| {
            let ports = card(active).idle_ports(Direction::Output, &[]);
            assert_eq!(ports.len(), 1);
            assert_eq!(ports[0].detail, "ライン出力");
            match ports[0].route.clone() {
                Route::Port { profile, .. } => profile,
                Route::Node(_) => unreachable!(),
            }
        };
        assert_eq!(route("output:digital").as_deref(), Some("output:analog"));
        assert_eq!(
            route("output:digital+input:analog").as_deref(),
            Some("output:analog+input:analog")
        );
        assert_eq!(route("output:analog"), None);
        assert!(card("off").idle_ports(Direction::Input, &[]).is_empty());
    }

    #[test]
    fn translates_descriptions() {
        assert_eq!(
            translate("Digital Stereo (HDMI 2) Output"),
            "デジタルステレオ(HDMI 2)出力"
        );
        assert_eq!(
            translate("Analog Surround 5.1 Output + Analog Stereo Input"),
            "アナログサラウンド5.1出力+アナログステレオ入力"
        );
        assert_eq!(translate("HDMI / DisplayPort 2"), "HDMI / DisplayPort 2");
    }

    #[test]
    fn parses_stream() {
        let stream = serde_json::from_str::<RawStream>(
            r#"{"index":7,"mute":false,"volume":{"front-left":{"value":32768}},
            "properties":{"application.name":"PipeWire ALSA [game]"}}"#,
        )
        .unwrap()
        .parse();
        assert_eq!((stream.id, stream.app.as_str()), (7, "game"));
        assert_eq!(stream.level.volume, 0.5);
    }
}
