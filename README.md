# baka-ui

Rust+GPUI製のWaylandデスクトップシェル。Hyprlandとniriに対応。

- ドック: アプリ、ワークスペース、状態表示、時計
- ランチャー
- クイックパネル: Wi-Fi、Bluetooth、おやすみモード、マイク、音量、明るさ、メディア、電源
- サウンドパネル: 出力先、入力元、アプリごとの音量、デバイスのモード
- 通知デーモンと通知センター
- OSD: 音量、マイクのミュート、明るさの変化
- 壁紙と配色の選択

## 必要なもの

- `zwlr_layer_shell_v1`対応のコンポジタとVulkan
- 音量: `wpctl`、`pactl`
- Wi-Fi: NetworkManager
- Bluetooth: BlueZ

## 使い方

```sh
cargo install --path .
```

他の通知デーモンが動いている間は、終了するまで通知を受け取らない。

### Hyprland(Lua)

```lua
hl.on("hyprland.start", function() hl.exec_cmd("baka-ui") end)
hl.bind("SUPER + SPACE", hl.dsp.exec_cmd("baka-ui toggle launcher"))
hl.bind("SUPER + A", hl.dsp.exec_cmd("baka-ui toggle quick"))
hl.bind("SUPER + N", hl.dsp.exec_cmd("baka-ui toggle notifications"))
hl.bind("SUPER + W", hl.dsp.exec_cmd("baka-ui toggle wallpapers"))
```

### niri

```kdl
spawn-at-startup "baka-ui"

binds {
    Mod+Space { spawn "baka-ui" "toggle" "launcher"; }
    Mod+A { spawn "baka-ui" "toggle" "quick"; }
    Mod+N { spawn "baka-ui" "toggle" "notifications"; }
    Mod+W { spawn "baka-ui" "toggle" "wallpapers"; }
}
```

他のコマンドは`baka-ui help`を参照。

## 設定

[config.example.toml](config.example.toml)を`~/.config/baka-ui/config.toml`に置く。反映には再起動が必要。

ドックの固定、選んだ壁紙と味は`~/.local/state/baka-ui/state.json`に保存され、設定ファイルより優先される。

## デザイン

キーボードを模した3つの素材で構成する。部品は`src/ui/mod.rs`、色は`src/theme.rs`にある。

- 筐体(`case`): パネルとドックの土台
- キー(`key`): 押せるもの。オンの間は沈む。`led`は稼働中を示す
- 表示窓(`display`): 時計、検索、曲、通知などの情報

配色はラムネ、メロン、みかん、いちご、ぶどうの5種で、それぞれライトとダークがある。`auto`では壁紙に近い味になる。

## ライセンス

[MIT](LICENSE)。ただし`assets/fonts`の[LINE Seed JP](https://seed.line.me/index_jp.html)は[OFL-1.1](assets/fonts/OFL.txt)。
