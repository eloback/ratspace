# Getting started

Ratspace is a Wayland desktop for Linux. You can run a graphical app in a
terminal pane and switch between the two without leaving the pane.

## Run Ratspace

Clone the repository and run Ratspace in a window on your Wayland desktop.

```sh
git clone https://github.com/orhun/ratspace
cd ratspace
cargo run
```

To start Ratspace from a Linux TTY instead, run `cargo run --features tty -- --tty`.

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

This example sets **Super** as the leader key in the multiplexer.

```toml
[bindings.multiplexer]
leader = "super"
```

To use **Super** in Space and resize mode too, set `leader` under
`[bindings.space]` and `[bindings.resize]`. Restart Ratspace to apply your changes.

Without a personal config, Ratspace uses the first `ratspace/ratspace.toml`
it finds in `XDG_CONFIG_DIRS` (by default, `/etc/xdg`). If no file exists,
Ratspace uses the built-in defaults.

## What's next?

- [Connect components](components.md) to your panes.
- [Control Ratspace from a script](api.md).
- [Customize shortcuts, fonts and colors](../../crates/ratspace/config/ratspace.toml).
