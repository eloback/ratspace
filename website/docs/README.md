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

[![A terminal connected to Activity and a Markdown preview in Space](../components/flight-deck.png)](../components/flight-deck.png)

## Configuration

Find your leader key under `[bindings.multiplexer]` in
[`crates/ratspace/config/ratspace.toml`](../../crates/ratspace/config/ratspace.toml).
To use **Super**, replace the existing `leader` line with this setting.

```toml
leader = "super"
```

To use the same key in Space and resize mode, also update `leader` under
`[bindings.space]` and `[bindings.resize]`. Restart Ratspace to apply your changes.

## What's next?

- [Connect components](components.md) to your panes.
- [Control Ratspace from a script](api.md).
- [Customize shortcuts, fonts and colors](../../crates/ratspace/config/ratspace.toml).
