# ratatui-smithay

Render a [Ratatui](https://ratatui.rs) cell buffer into a Smithay
`MemoryRenderBuffer`. [Ratspace](https://github.com/orhun/ratspace) uses this
renderer to draw terminal panes and overlays in its Wayland compositor.

Create a renderer with the output dimensions in pixels. Use `cell_size()` to
size the Ratatui buffer, then pass the rows that changed to `draw()`. The
renderer tracks damage so Smithay can update just the affected regions.

```rust
use ratatui::{buffer::Buffer, layout::Rect, widgets::{Paragraph, Widget}};
use ratatui_smithay::RatatuiSmithay;

fn main() -> anyhow::Result<()> {
    let mut renderer = RatatuiSmithay::new(
        800, 600, 16.0, "DejaVu Sans Mono", [220, 220, 220], [16, 20, 32],
    )?;
    let (cols, rows) = renderer.cell_size();
    let area = Rect::new(0, 0, cols, rows);
    let mut cells = Buffer::empty(area);
    Paragraph::new("Hello, Smithay!").render(area, &mut cells);
    renderer.draw(&cells, &[0], None)?;
    Ok(())
}
```

Use `pixels()` to access the live buffer or `snapshot()` to keep a copy of
the current frame.

Licensed under MIT or Apache-2.0, at your option.
