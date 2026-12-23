# Native Ratspace components

Press **Alt+E** to open the project explorer beside the focused pane. Press it
again to close the explorer in this tab. The source program keeps running.
Components support the same focus, resize, move and close actions as shell
panes in both the multiplexer and Space.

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

You can build and preview a component without starting Ratspace. From the
Ratspace checkout, run

```sh
cargo run -- component new ../my-panel
cd ../my-panel
cargo run
```

With `ratspace` on your PATH, use `ratspace component new my-panel` from any
directory. This creates a standalone Cargo project from the
[counter example](../crates/ratspace-component/examples/counter.rs).
It refuses to overwrite an existing directory.

Click or press **Enter** to increment the counter. Resize the terminal to
test your layout. **Ctrl+C** exits the preview. Edit `src/main.rs` and run
`cargo run` again. The preview uses the same component, input handler and
timer as the native pane. Only the preview reserves Ctrl+C.

The SDK is still unpublished. The generated `Cargo.toml` uses the local SDK
path. If the original checkout has moved, pass
`--sdk /path/to/ratspace/crates/ratspace-component` when creating the project.
When sharing the source, tell collaborators to point this dependency at their
own checkout. People using a prebuilt executable don't need the SDK.

## Open it as a native pane

From the generated project, build the binary and get its absolute path.

```sh
cargo build
realpath target/debug/my-panel
```

Add an entry to the existing `keys` array under `[bindings.multiplexer]` in
[ratspace.toml](../crates/ratspace/config/ratspace.toml). Use the path from above.

```toml
{ key = "u", action = "ToggleComponent", component = "/absolute/path/to/my-panel" },
```

Restart Ratspace once to load the binding. **Alt+U** now opens and closes
the component. After editing it, close the pane, run `cargo build` and
reopen it to try the updated binary. Ratspace itself can keep running.

You can also install with `cargo install --path .` and use `component = "my-panel"`
if the install directory is on Ratspace's PATH. The name `explorer` is reserved
for the built-in browser. The binding takes one executable, without shell
expansion or arguments. A binding in `[bindings.space]` works only in Space.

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
