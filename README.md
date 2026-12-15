# zjlazygit

Toggle a floating `lazygit` pane in Zellij for the current directory.

- One `lazygit` pane per working directory: every pane (and tab) sitting in the same
  `pwd` reuses the same `lazygit` pane, different directories get their own.
- The pane is moved to the current tab if it lives on another one.
- The pane is closed automatically when you quit `lazygit`.

**Alt+G** controls lazygit and **Alt+F** controls regular floating panes.
Each shortcut shows a hidden group, focuses a visible group that is behind the
other one, or hides the focused group. Both can stay open. Alt+F creates a
floating shell if no regular float exists. Alt+G brings an already visible
lazygit forward even if the foreground shell is in a different directory.

Use the local build below for independent shortcuts until a release includes
the `toggle_regular` message. Zellij's native `ToggleFloatingPanes` still
affects the entire layer.

## Install

Zellij downloads the plugin from the latest GitHub release; use this location in the
config below:

```kdl
zjlazygit location="https://github.com/iibabyy/zjlazygit/releases/latest/download/zjlazygit.wasm"
```

Zellij caches downloaded plugins by URL and doesn't fetch them again, so to pick up a
newer release, delete the cached `.wasm` (the all-digit file names in Zellij's cache
directory, e.g. `~/Library/Caches/org.Zellij-Contributors.Zellij/` on macOS) and start a
new session.

## Build from source

The plugin must be built for `wasm32-wasip1`:

```sh
rustup target add wasm32-wasip1
cargo build --release
mkdir -p ~/.config/zellij/plugins
cp target/wasm32-wasip1/release/zjlazygit.wasm ~/.config/zellij/plugins/zjlazygit.wasm
```

Then use `location="file:~/.config/zellij/plugins/zjlazygit.wasm"` instead.

`Cargo.toml` depends on the local `../zellij/zellij-tile` checkout; switch it to a
crates.io version of `zellij-tile` matching your Zellij if you don't have one.

## Configure (`~/.config/zellij/config.kdl`)

```kdl
plugins {
    zjlazygit location="https://github.com/iibabyy/zjlazygit/releases/latest/download/zjlazygit.wasm" {
        command "lazygit"   // command to run
        x "5%"              // floating pane geometry
        y "5%"
        width "90%"
        height "90%"
    }
}

load_plugins {
    zjlazygit
}

keybinds {
    shared_except "entersearch" "renametab" "renamepane" {
        bind "Alt f" {
            SwitchToMode "locked"
            MessagePlugin "zjlazygit" { name "toggle_regular"; }
        }
        bind "Alt g" {
            SwitchToMode "locked"
            MessagePlugin "zjlazygit" { name "toggle"; }
        }
    }
}
```

All plugin options are optional; the values above are the defaults.

## Grant permissions (once)

The plugin needs `ReadApplicationState`, `ChangeApplicationState` and `RunCommands`.
Zellij usually shows the permission prompt the first time the background instance
loads; answer `y`. If no prompt appears, open the plugin once and grant it there:

```sh
zellij plugin --floating -- https://github.com/iibabyy/zjlazygit/releases/latest/download/zjlazygit.wasm
```

The pane shows "permissions granted — you can close this pane". Re-do this after
changing the plugin location.

## Tests

```sh
cargo test --target aarch64-apple-darwin   # use your host triple
```

The toggle logic (`src/tracker.rs`) has no Zellij dependency; the plugin entry point is
compiled only for wasm.
