# Getting started

Ratspace is a Wayland desktop for Linux. You can run a graphical app in a
terminal pane and switch between the two without leaving the pane.

## Install Ratspace

### Download a binary

On x86-64 Linux, look for `ratspace-linux-x86_64.tar.gz` and its `.sha256`
file on [GitHub Releases](https://github.com/orhun/ratspace/releases).
The binary includes TTY support. If the release only lists source code,
[install with Cargo](#install-with-cargo).

Verify and install the binary from your downloads directory.

```sh
sha256sum -c ratspace-linux-x86_64.tar.gz.sha256 &&
  mkdir -p "$HOME/.local/bin" &&
  tar -xzf ratspace-linux-x86_64.tar.gz -C "$HOME/.local/bin" ratspace
```

The binary needs `libseat` and `libinput` even in windowed mode. On Debian
and Ubuntu, install them with `sudo apt install libseat1 libinput10`.

### Install with Cargo

To build from [crates.io](https://crates.io/crates/ratspace) or the repository,
install [Rust](https://rustup.rs/) 1.95 or newer and the development libraries.

<details>
<summary>Build dependencies on Debian and Ubuntu</summary>

```sh
sudo apt install build-essential pkg-config libfontconfig1-dev libgbm-dev \
  libinput-dev libseat-dev libudev-dev libwayland-dev libxkbcommon-dev
```

</details>

```sh
cargo install ratspace --locked --features tty
```

If you only want to run Ratspace in a window, `cargo install ratspace` is enough.

### Build from source

If your release is missing a feature in this guide, build the latest code.

```sh
git clone https://github.com/orhun/ratspace
cd ratspace
cargo install --locked --path crates/ratspace --features tty
```

## Run Ratspace

Run `ratspace` in a terminal on your Wayland desktop to open it in a window.
To start a desktop session from a Linux TTY, run `ratspace --tty`.

If your shell can't find `ratspace`, add `~/.local/bin` (download) or
`~/.cargo/bin` (Cargo) to your `PATH`.

## Try it out

**Leader** is the key you hold for shortcuts. You can [check or change it in Configuration](#configuration).

1. Run `firefox` in a terminal. Press **Leader+Enter** to switch between Firefox and its shell.
2. Press **Leader+N** to split the pane. Use **Leader+H** and **Leader+L** to move between panes.
3. Press **Leader+E** to open Explorer. Select `README.md` and press **p** to preview it.
4. Press **Leader+Space** to drag the panes around in Space. Press it again to tile them.

<div id="walkthrough">

[Play the interactive walkthrough](https://ratspace.io/demo/guide.html)

</div>

## Configuration

Ratspace reads `~/.config/ratspace/ratspace.toml` at startup. If you set
`XDG_CONFIG_HOME`, use `$XDG_CONFIG_HOME/ratspace/ratspace.toml` instead.

Create the directory and open the file in your editor.

```sh
config_dir="${XDG_CONFIG_HOME:-$HOME/.config}/ratspace"
mkdir -p "$config_dir"
${EDITOR:-vi} "$config_dir/ratspace.toml"
```

Only include settings you want to change. Everything else keeps its
[built-in defaults](../../crates/ratspace/config/ratspace.toml).
A `keys` list replaces all shortcuts in its section.

Without a personal config, Ratspace uses the first `ratspace/ratspace.toml`
it finds in `XDG_CONFIG_DIRS` (by default, `/etc/xdg`). If no file exists,
Ratspace uses the built-in defaults.

### Leader key

This example sets **Super** as the leader key in the multiplexer.

```toml
[bindings.multiplexer]
leader = "super"
```

To use **Super** everywhere, also set `leader` under `[bindings.space]`,
`[bindings.move]` and `[bindings.resize]`. Restart Ratspace to apply your changes.

### Move and resize panes

Press **Leader+M** to move the focused pane or **Leader+R** to resize it.
Use the arrow keys or **H/J/K/L**. You can let go of **Leader**.
Press **Enter**, **Esc** or the same shortcut again to finish.

Each keypress swaps a tiled pane with its neighbor. For floating panes and
panes in Space, hold a direction to move freely.

If you already set `keys` under `[bindings.multiplexer]`, add
`{ key = "m", action = "MoveMode" }` to that list. Customize the direction
keys in `[bindings.move]` and `[bindings.resize]`.

### Status bar

By default, hold **Leader+Shift** to show the status bar. Hold **Leader**
alone to see just the tab numbers. To change the shortcut, edit the
`ShowBar` binding under `[bindings.multiplexer]`.

Install [i3status](https://i3wm.org/docs/i3status.html) with your package
manager. Ratspace starts it automatically. Set `output_format = "i3bar"` in
the `general` section of `~/.config/i3status/config`. If you don't have a
config yet, this example shows a clock.

```text
general {
    output_format = "i3bar"
}

order += "tztime local"

tztime local {
    format = "%H:%M"
}
```

Ratspace uses these defaults for `[bar]` in `ratspace.toml`.

```toml
[bar]
command = ["i3status"]
position = "top"
font_size = 22.0
status_colors = "provider"
```

Set `position = "bottom"` to move the bar or `status_colors = "theme"` to
use your `[theme.bar]` colors. You can use any command that speaks the
i3bar protocol. Restart Ratspace to apply your changes.

## What's next?

- [Connect components](components.md) to your panes.
- [Control Ratspace from a script](api.md).
- [Customize shortcuts, fonts and colors](../../crates/ratspace/config/ratspace.toml).
