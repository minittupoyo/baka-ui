use std::{
    collections::HashMap,
    env, fs,
    os::unix::process::CommandExt as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    thread,
};

use gpui::{App, Context};

use super::command;
use crate::config::{Store, config, home};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// `.desktop`を除いたファイルID
    pub id: String,
    pub name: String,
    pub description: String,
    pub keywords: String,
    pub icon: Option<PathBuf>,
    pub hidden: bool,
    icon_name: String,
    exec: Vec<String>,
    terminal: bool,
    directory: Option<PathBuf>,
    wm_class: String,
    pub actions: Vec<DesktopAction>,
}

/// 「新しいウィンドウ」など、アプリが用意した操作
#[derive(Clone, Debug, PartialEq)]
pub struct DesktopAction {
    pub name: String,
    exec: Vec<String>,
}

#[derive(Default)]
pub struct Apps {
    pub entries: Vec<Arc<Entry>>,
    theme: Option<String>,
    fallback_icons: HashMap<String, Option<PathBuf>>,
    scanning: bool,
}

impl Apps {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self::default();
        this.rescan(cx);
        this
    }

    pub fn rescan(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let theme = config(cx).icon_theme.clone().or_else(|| self.theme.clone());
        let scan = cx.background_executor().spawn(async move {
            let theme = theme.or_else(system_icon_theme);
            (scan(theme.as_deref()), theme)
        });
        cx.spawn(async move |this, cx| {
            let (entries, theme) = scan.await;
            this.update(cx, |this, cx| {
                this.scanning = false;
                this.theme = theme;
                if this.entries.len() != entries.len()
                    || this.entries.iter().zip(&entries).any(|(a, b)| **a != *b)
                {
                    this.entries = entries.into_iter().map(Arc::new).collect();
                    this.fallback_icons.clear();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn get(&self, id: &str) -> Option<&Arc<Entry>> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// ウィンドウのapp_idに対応するエントリを探す
    pub fn for_window(&self, app_id: &str) -> Option<&Arc<Entry>> {
        if app_id.is_empty() {
            return None;
        }
        let same = |value: &str| value.eq_ignore_ascii_case(app_id);
        let visible = || self.entries.iter().filter(|entry| !entry.hidden);
        self.get(app_id)
            .or_else(|| self.entries.iter().find(|entry| same(&entry.id)))
            .or_else(|| self.entries.iter().find(|entry| same(&entry.wm_class)))
            .or_else(|| visible().find(|entry| entry.id.rsplit('.').next().is_some_and(same)))
            .or_else(|| {
                visible().find(|entry| {
                    entry
                        .exec
                        .first()
                        .and_then(|program| program.rsplit('/').next())
                        .is_some_and(same)
                })
            })
    }

    /// エントリのないアプリのアイコン
    pub fn icon_for(&mut self, name: &str) -> Option<PathBuf> {
        let theme = self.theme.as_deref();
        self.fallback_icons
            .entry(name.into())
            .or_insert_with(|| {
                find_icon(name, theme).or_else(|| find_icon(&name.to_lowercase(), theme))
            })
            .clone()
    }
}

impl Entry {
    pub fn launch(&self, cx: &mut App) {
        self.run(self.exec.clone(), cx);
    }

    pub fn launch_action(&self, action: &DesktopAction, cx: &mut App) {
        self.run(action.exec.clone(), cx);
    }

    fn run(&self, mut command: Vec<String>, cx: &mut App) {
        if self.terminal {
            let terminal = config(cx)
                .terminal
                .clone()
                .or_else(|| env::var("TERMINAL").ok())
                .or_else(|| {
                    ["kitty", "foot", "alacritty", "ghostty", "xterm"]
                        .into_iter()
                        .find(|name| in_path(name))
                        .map(Into::into)
                });
            let Some(terminal) = terminal else {
                log::error!("no terminal found for {}", self.id);
                return;
            };
            command.splice(0..0, [terminal, "-e".into()]);
        }
        spawn(command, self.directory.clone());
        Store::update(cx, |store| {
            *store.launches.entry(self.id.clone()).or_default() += 1;
        });
    }
}

pub fn spawn(command: Vec<String>, directory: Option<PathBuf>) {
    let Some((program, arguments)) = command.split_first() else {
        return;
    };
    let child = Command::new(program)
        .args(arguments)
        .current_dir(directory.filter(|path| path.is_dir()).unwrap_or_else(home))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    match child {
        // ゾンビを残さない
        Ok(mut child) => _ = thread::spawn(move || child.wait()),
        Err(error) => log::error!("failed to launch {program}: {error}"),
    }
}

fn in_path(program: &str) -> bool {
    env::var_os("PATH").is_some_and(|path| {
        env::split_paths(&path).any(|directory| directory.join(program).is_file())
    })
}

fn system_icon_theme() -> Option<String> {
    let output = command(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "icon-theme"],
    )
    .ok()?;
    let name = output.trim().trim_matches('\'');
    (!name.is_empty()).then(|| name.into())
}

fn find_icon(name: &str, theme: Option<&str>) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|path| path.is_file());
    }
    // GPUIが読めない形式は除く
    let readable = |path: &PathBuf| path.extension().is_none_or(|kind| kind != "xpm");
    freedesktop_icons::lookup(name)
        .with_size(64)
        .with_theme(theme.unwrap_or("hicolor"))
        .find()
        .filter(readable)
        .or_else(|| {
            ["svg", "png"]
                .iter()
                .map(|kind| PathBuf::from(format!("/usr/share/pixmaps/{name}.{kind}")))
                .find(|path| path.is_file())
        })
}

fn data_directories() -> Vec<PathBuf> {
    let user = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"));
    let system = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let mut directories = vec![user];
    directories.extend(env::split_paths(&system));
    directories
}

fn scan(theme: Option<&str>) -> Vec<Entry> {
    let locales = locales();
    let desktops: Vec<String> = env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .map(Into::into)
        .collect();

    let mut entries = HashMap::<String, Option<Entry>>::new();
    for directory in data_directories() {
        let root = directory.join("applications");
        let mut files = Vec::new();
        collect(&root, &mut files);
        for path in files {
            let Ok(relative) = path.strip_prefix(&root) else {
                continue;
            };
            let id = relative
                .with_extension("")
                .to_string_lossy()
                .replace('/', "-");
            // 先に見つかったディレクトリのものが優先される
            entries.entry(id).or_insert_with_key(|id| {
                parse(id, &fs::read_to_string(&path).ok()?, &locales, &desktops)
            });
        }
    }

    let mut entries: Vec<Entry> = entries.into_values().flatten().collect();
    for entry in &mut entries {
        entry.icon = find_icon(&entry.icon_name, theme);
    }
    entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.id.clone()));
    entries
}

fn collect(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(items) = fs::read_dir(directory) else {
        return;
    };
    for path in items.flatten().map(|item| item.path()) {
        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|kind| kind == "desktop") {
            files.push(path);
        }
    }
}

/// `ja_JP.UTF-8`なら`["ja_JP", "ja"]`
fn locales() -> Vec<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| env::var(name).ok().filter(|value| !value.is_empty()))
        .unwrap_or_default();
    let full = locale.split(['.', '@']).next().unwrap_or_default();
    let language = full.split('_').next().unwrap_or_default();
    [full, language]
        .into_iter()
        .filter(|value| !value.is_empty())
        .map(Into::into)
        .collect()
}

fn section<'a>(text: &'a str, header: &str) -> HashMap<&'a str, &'a str> {
    text.lines()
        .skip_while(|line| line.trim() != header)
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

fn localized(fields: &HashMap<&str, &str>, key: &str, locales: &[String]) -> String {
    locales
        .iter()
        .find_map(|locale| fields.get(format!("{key}[{locale}]").as_str()))
        .or_else(|| fields.get(key))
        .map(|value| unescape(value))
        .unwrap_or_default()
}

fn parse(id: &str, source: &str, locales: &[String], desktops: &[String]) -> Option<Entry> {
    let fields = section(source, "[Desktop Entry]");
    let text = |key: &str| localized(&fields, key, locales);
    let flag = |key: &str| fields.get(key) == Some(&"true");
    let lists_desktop = |key: &str| {
        fields.get(key).map(|value| {
            value
                .split(';')
                .any(|name| desktops.iter().any(|desktop| desktop == name))
        })
    };

    if fields.get("Type") != Some(&"Application") || flag("Hidden") {
        return None;
    }
    let description = match text("GenericName") {
        generic if generic.is_empty() => text("Comment"),
        generic => generic,
    };
    Some(Entry {
        id: id.into(),
        name: text("Name"),
        description,
        keywords: text("Keywords").replace(';', " "),
        icon: None,
        hidden: flag("NoDisplay")
            || lists_desktop("OnlyShowIn") == Some(false)
            || lists_desktop("NotShowIn") == Some(true),
        icon_name: text("Icon"),
        exec: parse_exec(&unescape(fields.get("Exec")?))?,
        terminal: flag("Terminal"),
        directory: fields.get("Path").map(PathBuf::from),
        wm_class: text("StartupWMClass"),
        actions: fields
            .get("Actions")
            .unwrap_or(&"")
            .split(';')
            .filter(|id| !id.is_empty())
            .filter_map(|id| {
                let fields = section(source, &format!("[Desktop Action {id}]"));
                Some(DesktopAction {
                    name: Some(localized(&fields, "Name", locales))
                        .filter(|name| !name.is_empty())?,
                    exec: parse_exec(&unescape(fields.get("Exec")?))?,
                })
            })
            .collect(),
    })
}

fn unescape(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            result.push(character);
            continue;
        }
        match characters.next() {
            Some('s') => result.push(' '),
            Some('n') => result.push('\n'),
            Some('t') => result.push('\t'),
            Some('r') => result.push('\r'),
            Some('\\') => result.push('\\'),
            Some(other) => result.extend(['\\', other]),
            None => {}
        }
    }
    result
}

fn parse_exec(exec: &str) -> Option<Vec<String>> {
    let arguments: Vec<String> = shell_words::split(exec)
        .ok()?
        .into_iter()
        .filter_map(|argument| {
            let mut result = String::new();
            let mut characters = argument.chars();
            let mut had_code = false;
            while let Some(character) = characters.next() {
                match character {
                    '%' => match characters.next() {
                        Some('%') => result.push('%'),
                        _ => had_code = true,
                    },
                    _ => result.push(character),
                }
            }
            (!had_code || !result.is_empty()).then_some(result)
        })
        .collect();
    (!arguments.is_empty()).then_some(arguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_field_codes() {
        assert_eq!(
            parse_exec(r#"env A=1 "/opt/my app/run" --rate=50%% --url %U @@u %u @@"#).unwrap(),
            [
                "env",
                "A=1",
                "/opt/my app/run",
                "--rate=50%",
                "--url",
                "@@u",
                "@@"
            ]
        );
        assert_eq!(parse_exec("%U"), None);
    }

    #[test]
    fn parses_localized_entry() {
        let text = "# comment\n[Desktop Entry]\nType=Application\nName=Files\nName[ja]=ファイル\n\
                    Comment=Browse\nExec=files %U\nOnlyShowIn=GNOME;\n\
                    Actions=new;missing;\n\
                    [Desktop Action new]\nName=New\nName[ja]=新規\nExec=files --new %U\n";
        let entry = parse(
            "files",
            text,
            &["ja_JP".into(), "ja".into()],
            &["niri".into()],
        )
        .unwrap();
        assert_eq!(entry.name, "ファイル");
        assert_eq!(entry.description, "Browse");
        assert_eq!(entry.exec, ["files"]);
        assert!(entry.hidden);
        assert_eq!(entry.actions.len(), 1);
        assert_eq!(entry.actions[0].name, "新規");
        assert_eq!(entry.actions[0].exec, ["files", "--new"]);
        assert!(!parse("files", text, &[], &["GNOME".into()]).unwrap().hidden);
    }

    #[test]
    fn matches_windows() {
        let entry = |id: &str, class: &str, exec: &str| {
            Arc::new(Entry {
                id: id.into(),
                wm_class: class.into(),
                exec: vec![exec.into()],
                ..Default::default()
            })
        };
        let apps = Apps {
            entries: vec![
                entry("org.gnome.Nautilus", "", "nautilus"),
                entry("code", "Code", "/usr/bin/code"),
                entry("helium", "", "/opt/helium-browser"),
            ],
            ..Default::default()
        };
        let find = |id| apps.for_window(id).map(|entry| entry.id.as_str());
        assert_eq!(find("nautilus"), Some("org.gnome.Nautilus"));
        assert_eq!(find("Code"), Some("code"));
        assert_eq!(find("helium-browser"), Some("helium"));
        assert_eq!(find("unknown"), None);
        assert_eq!(find(""), None);
    }
}
