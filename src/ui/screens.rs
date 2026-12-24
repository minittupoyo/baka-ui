use std::collections::HashMap;

use anyhow::Result;
use gpui::{AnyWindowHandle, App, DisplayId, Global, Task};

use super::{dock, wallpaper};

/// 出力ごとに常駐するウィンドウ
#[derive(Default)]
struct Screens(HashMap<DisplayId, Vec<AnyWindowHandle>>);

impl Global for Screens {}

pub fn init(cx: &mut App) {
    cx.set_global(Screens::default());
    sync(cx);
    cx.observe_displays(|_, cx| sync(cx)).detach();
}

fn sync(cx: &mut App) {
    let displays: Vec<DisplayId> = cx.displays().iter().map(|display| display.id()).collect();

    let mut removed = Vec::new();
    cx.global_mut::<Screens>().0.retain(|id, windows| {
        let connected = displays.contains(id);
        if !connected {
            removed.append(windows);
        }
        connected
    });
    for window in removed {
        remove(window, cx);
    }

    for id in displays {
        if cx.global::<Screens>().0.contains_key(&id) {
            continue;
        }
        cx.global_mut::<Screens>().0.insert(id, Vec::new());
        let wallpaper = wallpaper::open(id, cx);
        register(id, wallpaper, cx);
        let dock = dock::open(id, cx);
        register(id, dock, cx);
    }
}

fn register(id: DisplayId, window: Task<Result<AnyWindowHandle>>, cx: &mut App) {
    cx.spawn(async move |cx| match window.await {
        Ok(window) => cx.update(|cx| match cx.global_mut::<Screens>().0.get_mut(&id) {
            Some(windows) => windows.push(window),
            // 開いている間に出力が外れた
            None => remove(window, cx),
        }),
        Err(error) => log::error!("failed to open window: {error:#}"),
    })
    .detach();
}

fn remove(window: AnyWindowHandle, cx: &mut App) {
    window
        .update(cx, |_, window, _| window.remove_window())
        .ok();
}
