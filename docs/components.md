# Native Ratspace components

Components support the same focus, resize, move and close actions as shell
panes in both the multiplexer and Space.

## Try a component

Build the [counter example](../crates/ratspace-component/examples/counter.rs)
from the workspace root.

```sh
cargo build -p ratspace-component --example counter
realpath target/debug/examples/counter
```

Add an entry to the existing `keys` array under `[bindings.multiplexer]` in
[ratspace.toml](../crates/ratspace/config/ratspace.toml). Use the path from above.

```toml
{ key = "u", action = "ToggleComponent", component = "/absolute/path/to/my-panel" },
```

Restart Ratspace once to load the binding. **Alt+U** now opens and closes
the component. Use a name on Ratspace's PATH or an absolute path.
The binding takes one executable, without shell expansion or arguments.
A binding in `[bindings.space]` works only in Space.

## Implement a component

Add a path dependency on `crates/ratspace-component` in your project. A minimal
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
  any compatible widget library. The SDK re-exports Ratatui and Crossterm.
- The [workspace API](workspace-api.md) is available through
  `RATSPACE_SOCKET`. `RATSPACE_PANE` identifies this component and
  `RATSPACE_SOURCE_PANE` identifies the launching pane, which may have since
  closed. Use the existing status API to report work.

Each instance is a separate process with the user's permissions. Only run
components you trust. There is no sandbox. In native panes, standard input and output carry
the SDK protocol, so use stderr for logs. Ratspace terminates the process
when its pane closes. An exiting component closes its own pane.

Protocol version 1 uses newline-delimited JSON over pipes. The host sends
input and tick requests. The component sends complete frames composed of
styled text runs. The host limits frames to 8 MiB and 262,144 cells, and
discards frames for obsolete sizes. See the [wire types](../crates/ratspace-component/src/protocol.rs)
for the current format.
