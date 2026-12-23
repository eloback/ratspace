# Native Ratspace components

Press **Alt+E** to open the project explorer beside the focused pane. Press it
again to close the explorer in this tab. The source program keeps running.
Components support the same focus, resize, move and close actions as shell
panes in both the multiplexer and Space.

In Space, a line connects each component to the pane that launched it. Move
either pane and the line follows. In the multiplexer, look for a short join
where their borders touch. Closing the source removes the line.

## Explore a project

Ratspace starts the explorer in the foreground job's working directory, falling
back to the shell's directory. It opens the local Git repository root when
available. Outside a repository it browses the launch directory. To change
projects, close the explorer, switch to another shell or directory, and reopen it.

| Input | Action |
| --- | --- |
| Click a row, Enter or Right | Expand a directory or open a preview |
| Up / Down, k / j | Navigate rows or scroll a preview |
| Left or Backspace in the tree | Collapse a directory or move to the parent |
| c or click the tree header | Switch between the tree and changed files |
| d | Show the selected diff or switch between file and diff |
| Esc, Backspace or click the preview header | Return to the tree |
| Page Up / Page Down, Home / End | Scroll a preview |
| Left / Right in a preview | Scroll horizontally |
| r | Refresh the current view |

Changes include staged and unstaged edits against HEAD, deleted paths, and
untracked files. Selecting a changed file in the changes list opens its diff.
The tree refreshes about every two seconds while visible. Previews are
read-only and limited to 512 KiB. No editor or shell is started.

## Create a component

Run these commands in a Ratspace shell. `RATSPACE_BIN` points to the running
build's CLI, including when you started the desktop with `cargo run`.

```sh
"$RATSPACE_BIN" component new my-panel
"$RATSPACE_BIN" component run my-panel
```

The first command creates a standalone Cargo project from the
[counter example](../crates/ratspace-component/examples/counter.rs). It refuses
to overwrite an existing directory. The second builds the project and opens a
native pane. Click or press **Enter** to increment the counter.

Edit `my-panel/src/main.rs` and repeat the run command. Ratspace replaces the
process in the same pane, preserving its ID and layout while resetting the
component's in-memory state. A failed build leaves the current pane running.
**Alt+Q** closes the focused pane.

- Inside the project, `ratspace component run` defaults to the current directory.
  A manifest path or a prebuilt executable works too. Use `--bin NAME` for a
  Cargo project with multiple binaries. The name `explorer` opens the built-in
  browser. Use `./explorer` for a local project with that name.
- The component starts in the source pane's working directory. Use
  `--pane pane-1` to choose a different source. By default the CLI uses
  `RATSPACE_PANE` inside Ratspace, or the active pane when connecting externally.
- Without a running desktop, use `cargo run -- component new ../my-panel`
  from the Ratspace checkout. Then `cd ../my-panel` and `cargo run` for a
  terminal preview. Only the preview reserves **Ctrl+C** to exit.
- The SDK is unpublished. The generated manifest points at a local SDK
  checkout. Pass `--sdk /path/to/ratspace/crates/ratspace-component` to
  `component new` if it moved. Share that dependency path with collaborators
  or distribute a prebuilt binary.

## Give an agent a task

For example, ask an agent running in a Ratspace shell to do the following.

> Build a Ratspace component called git-summary that shows the current branch
> and changed file count. Use "$RATSPACE_BIN" component new git-summary, edit
> its src/main.rs, then use "$RATSPACE_BIN" component run git-summary --json.
> Verify the displayed text with component inspect and report the pane ID.

`run --json` writes build diagnostics to stderr and prints a receipt on stdout
after the new process draws its first frame. The CLI waits up to five seconds
after launch. A timeout can leave a slow component running.

```json
{"id":"pane-2","pid":1234,"component":"/path/to/git-summary","source_pane":"pane-1","ready":true,"reloaded":false}
```

Use the returned ID to check what the component rendered. This works even
when the desktop is zoomed out. Inspection reads the component's cell buffer
and cannot read shell output.

```sh
"$RATSPACE_BIN" component inspect pane-2 --json
```

An agent running outside Ratspace can use `ratspace` on PATH and pass
`--socket PATH` if several instances are running. It needs access to the
desktop's local socket. See the [workspace API](workspace-api.md#native-components).

## Optional keyboard shortcut

Add an entry to the existing `keys` array under `[bindings.multiplexer]` in
[ratspace.toml](../crates/ratspace/config/ratspace.toml). Use the absolute
executable path from the launch receipt or a name on Ratspace's PATH.

```toml
{ key = "u", action = "ToggleComponent", component = "/absolute/path/to/my-panel" },
```

Restart Ratspace to load the binding. **Alt+U** opens and closes the component.
A binding in `[bindings.space]` works only in Space. Bindings take one executable
without shell expansion or arguments.

## Implement a component

Replace the counter in `src/main.rs` with any Ratatui widgets. A minimal
read-only component only needs `render`.

```rust
use ratspace_component::{
    Component,
    ratatui::{buffer::Buffer, widgets::{Paragraph, Widget}},
};

struct Hello;

impl Component for Hello {
    fn render(&mut self, buffer: &mut Buffer) {
        Paragraph::new("Hello from a native pane").render(buffer.area, buffer);
    }
}

fn main() -> std::io::Result<()> {
    ratspace_component::run(Hello)
}
```

- Implement `event` for Crossterm keyboard, pointer, paste, focus and resize
  events. The compositor handles its own shortcuts first. Coordinates are
  zero-based cells relative to the pane's content, even after panning in Space.
- Return `true` from `event` or `tick` to redraw. A resize always redraws.
  Use `tick` for occasional updates. Keep input handling short and do expensive
  work in a worker if the component needs to stay interactive during it.
- `render` receives a cleared Ratatui buffer. Use ordinary Ratatui widgets or
  ratcn's `render_into` and `handle_event`. The SDK re-exports Ratatui and
  Crossterm. The [explorer](../crates/ratspace/src/components/explorer/mod.rs) uses ratcn.
- The [workspace API](workspace-api.md) is available through
  `RATSPACE_SOCKET`. `RATSPACE_PANE` identifies this component and
  `RATSPACE_SOURCE_PANE` identifies the launching pane, which may have since
  closed. Use the existing status API to report work.

Each instance is a separate process with the user's permissions. Only run
components you trust. There is no sandbox. In native panes, standard input and output carry
the SDK protocol, so use stderr for logs. Ratspace terminates the process
when its pane closes. An exiting component closes its own pane.

## Display protocol

Rebuild existing components against the current SDK. Version 2 changes the
display encoding. Component authors still render a complete Ratatui buffer.

The host sends newline-delimited JSON input and tick requests over stdin.
The SDK compares the new buffer to its last sent buffer. It writes a binary
reset for the initial size and each size change, then sends only changed cells.
Identical draws produce no output. Each update depends on earlier updates on
the same pipe, so the host applies them in order.

Each stdout packet starts with a little-endian u32 payload length, capped at
8 MiB. The payload contains u16 width and height, a reset byte and consecutive
runs of cells with the same style. A reset starts with a blank grid. Each run
stores a u32 row-major start index, u32 cell count, foreground, background and
underline colors, u16 modifier bits and one NUL-terminated UTF-8 symbol per
cell. An empty symbol represents a space. The grid is limited to 262,144 cells.
See the [codec](../crates/ratspace-component/src/protocol.rs) for color tags.
