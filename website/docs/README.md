# Getting started

Run terminals and graphical apps side by side on Linux.

## Install Ratspace

**Cargo**

```sh
cargo install ratspace --features tty
```

**[Release binary](https://github.com/orhun/ratspace/releases)** (x86-64 Linux, when available)

```sh
curl -fsSLO https://ratspace.io/install.sh && sh install.sh
export PATH="$HOME/.local/bin:$PATH"
```

<details>
<summary>Build from source</summary>

```sh
cargo install --git https://github.com/orhun/ratspace --features tty ratspace
```

</details>

## Run Ratspace

Run `ratspace` in a Wayland session or `ratspace --tty` from a Linux TTY.

## Try it out

Hold your [Leader key](#configuration) for shortcuts.

1. Run `firefox`. Press **Leader+Enter** to switch between Firefox and its shell.
2. Split with **Leader+N**. Move between panes with **Leader+H** and **Leader+L**.
3. Open Explorer with **Leader+E**. Select `README.md` and press **p** to preview it.
4. Press **Leader+Space** to drag panes around. Press it again to tile them.

<div id="walkthrough">

[Play the interactive walkthrough](https://ratspace.io/demo/guide.html)

</div>

To move or resize a pane, press **Leader+M** or **Leader+R**, use the arrow
keys, then press **Enter**.

## Configuration

Download the [default config](../../crates/ratspace/config/ratspace.toml) if you don't have one yet.

```sh
config="${XDG_CONFIG_HOME:-$HOME/.config}/ratspace/ratspace.toml"
test -e "$config" || curl -fsSL --create-dirs --remove-on-error \
  https://ratspace.io/ratspace.toml -o "$config"
```

Set `leader` under `[bindings.multiplexer]`, for example `leader = "super"`.
Space, move and resize each have their own `leader`. Restart Ratspace to apply changes.

### Status bar

Hold **Leader+Shift** for the status bar or **Leader** for tab numbers.
Install [i3status](https://i3wm.org/docs/i3status.html) for the default bar,
or use any command that speaks the [i3bar protocol](https://i3wm.org/docs/i3bar-protocol.html).
