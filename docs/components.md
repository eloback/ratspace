# Native Ratspace components

A native component is a program that draws an interactive interface directly
in a Ratspace pane. You can use one to review a diff beside an editor, monitor
a build, or keep a dashboard open while you work.

Each component runs in its own process without a shell or pseudoterminal
(PTY). Ratspace sends it input and resize events and displays the cells it
draws. The [component SDK](#implement-a-component) lets you combine Ratatui
widgets and ratcn controls in the same pane.

When you launch a component, it opens beside its source pane. The original
program keeps running. You can focus, resize, move and close either pane
independently in the multiplexer and Space.

In Space, a line runs from the source pane to its component. A small arrow
points into the component and follows it as you move either pane. In the
multiplexer, the arrow appears where the two borders touch. Closing the
source removes the connection.

## Built-in components

The built-ins use the same SDK as components you [build yourself](#create-a-component).
Press a shortcut from a source pane to open its component. Press it again
from either pane to close that instance.

| Shortcut | Component | Purpose |
| --- | --- | --- |
| **Alt+E** | `explorer` | Browse project files and Git changes |
| **Alt+A** | `activity` | Find blocked tasks, errors and progress reports |
| **Alt+P** | `ports` | Inspect listening ports and active connections |

Activity and Ports open on the source pane by default. Press **Tab** or
click the header to switch between that pane and the whole workspace.
Use **↑/↓**, **j/k** or the scroll wheel to select a row. Press **Enter**
or click a row to jump to its owner. Both lists refresh about every two
seconds while visible. Press **r** to refresh immediately.

### Explore a project

Press **Alt+E** to browse files and review Git diffs beside the focused pane.
Press it again to close the explorer attached to that pane. You can also launch it from
a Ratspace shell, where `RATSPACE_BIN` points to the running build's CLI.

```sh
"$RATSPACE_BIN" component run explorer
```

The tree follows the source terminal’s working directory, including
subdirectories inside a Git repository. Run `cd src` in the source pane and
the explorer will show the contents of `src` on its next refresh. Press **c**
to see changes across the entire repository.

Ratspace uses the foreground job’s directory when available and falls back
to the shell’s directory. A directory change closes the old preview. If the
source closes or its directory becomes unavailable, the explorer keeps the
last directory it could read.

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

### Activity

Press **Alt+A** to see [program reports](workspace-api.md#program-status)
from the launching pane. Blocked requests appear first, followed by failures,
work in progress and completed tasks. Programs must report their status to
appear here. To try it from a Ratspace shell, run the following commands.

```sh
"$RATSPACE_BIN" status working "Running tests" --app cargo --progress 60
"$RATSPACE_BIN" component run activity
```

### Ports

Focus Firefox and press **Alt+P** to see sockets owned by its Wayland client
and worker processes. A separate service running in the shell behind Firefox
stays out of this view. If the shell itself is visible, Ports follows its
process tree instead. The workspace view includes both apps and shells across
all tabs in this Ratspace instance.

Each row starts with the local port. The second line shows the listening or
bound address, or the peer address for a connection. Ports reads Linux
`/proc` data for TCP and UDP over IPv4 and IPv6. It cannot reliably separate
browser tabs or windows sharing a process. Permissions, detached processes
and separate network namespaces can limit what appears.

To open either monitor from the CLI, choose the source with `--pane` or
start in the workspace view with `--scope workspace`.

```sh
ratspace component run ports --pane pane-1
ratspace component run activity --scope workspace
```

## Create a component

### Counter starter template

The [counter template](../crates/ratspace-component/examples/counter.rs)
shows how to update a Ratatui label with an interactive ratcn button. Run
these commands in a Ratspace shell to create and open your own copy.

```sh
"$RATSPACE_BIN" component new my-panel
"$RATSPACE_BIN" component run my-panel
```

`component new` creates a standalone Cargo project and refuses to overwrite an
existing directory. `component run` builds the project and opens a native pane.
Click the button or press **Enter** to increment the counter.

Edit `my-panel/src/main.rs` and repeat the run command. Ratspace replaces the
process in the same pane, preserving its ID and layout while resetting the
component's in-memory state. A failed build leaves the current pane running.
**Alt+Q** closes the focused pane.

### Launch and preview options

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

### Read the source pane

Use `Scope::current().snapshot()?` in a component to get a JSON workspace
snapshot. By default the compositor sends only the source pane, its graphical
apps and its tab. Switching focus leaves the source unchanged. If it closes,
the snapshot contains empty lists. Use `--scope workspace` with `component run`
to start with all panes instead.

The SDK reads `RATSPACE_COMPONENT_SCOPE` and `RATSPACE_SOURCE_PANE`.
Scope filters the data requested through this helper. Components still run with
your user's permissions and can independently access the workspace API.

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

The generated project only depends on `ratspace-component`. A single import
brings in Ratatui's layout and styling tools, ratcn widgets, and Crossterm
input events. You can mix widgets in the same buffer.

```rust
use ratspace_component::prelude::*;

struct Build;

impl Component for Build {
    fn render(&mut self, buffer: &mut Buffer) {
        let [title, bar] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(buffer.area);
        Paragraph::new("Building Ratspace").bold().render(title, buffer);
        ProgressWidget::new(0.75).render(bar, buffer);
    }
}

fn main() -> std::io::Result<()> {
    run(Build)
}
```

- Use `Paragraph`, `Block` or `widgets::List` for standard Ratatui widgets.
  ratcn's display widgets such as `ProgressWidget` and `ButtonWidget` also
  implement `Widget`. They need no event handling.
- For interactive controls such as `ratcn::Button` or `ratcn::List`, keep a
  `Ratcn` on your component. Register controls with `render_into` and pass
  input to `handle_event`. See the [counter](../crates/ratspace-component/examples/counter.rs)
  and [explorer](../crates/ratspace/src/components/explorer/mod.rs).
- The full crates are available as `ratspace_component::ratatui`,
  `ratspace_component::ratcn` and `ratspace_component::crossterm`.
- Implement `event` for Crossterm keyboard, pointer, paste, focus and resize
  events. The compositor handles its own shortcuts first. Coordinates are
  zero-based cells relative to the pane's content, even after panning in Space.
- Return `true` from `event` or `tick` to redraw. A resize always redraws.
  Use `tick` for occasional updates. Keep input handling short and do expensive
  work in a worker if the component needs to stay interactive during it.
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
