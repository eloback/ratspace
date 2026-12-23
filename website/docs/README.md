# Getting started with Ratspace

Ratspace is a terminal-first desktop for Linux. A terminal and the graphical
apps you launch from it share a pane. You can tile panes in the multiplexer
or move them freely in Space.

## Launch Ratspace

From the repository root, run Ratspace in a window on your Wayland desktop.

```sh
cargo run
```

To run it directly from a Linux TTY, enable the TTY backend.

```sh
cargo run --features tty -- --tty
```

## Try your first workspace

1. Launch a graphical app from the terminal. Press **Alt+Enter** to switch
   between the app and its terminal.
2. Press **Alt+N** to open a second pane. Use **Alt+H** and **Alt+L** to
   switch focus.
3. Press **Alt+C** and choose **Explorer** to browse the focused pane’s
   project. Select a file and press **P** to open a linked **Preview**.
4. Press **Alt+Space** to see those panes in Space. Drag a pane to move it,
   then press **Alt+Space** again to return to the multiplexer.

Customize shortcuts, fonts and colors in [ratspace.toml](../../crates/ratspace/config/ratspace.toml).

## Go further

- Explore the [built-in components](components.md), connect panes or
  [build your own component](components.md#create-a-component).
- Use the [workspace API and CLI](workspace-api.md) to control panes from a
  script, [report progress](workspace-api.md#program-status) and listen for events.
