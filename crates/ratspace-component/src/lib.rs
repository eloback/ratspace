//! Write a Ratspace component as a standalone executable.
//! Implement [`Component`] and call [`run`]. The host supplies input and a
//! pane-local cell grid. Standard input and output belong to the protocol.
//!
//! Import [`prelude`] for Ratatui widgets, ratcn controls and input events.
//! ```
//! use ratspace_component::prelude::*;
//!
//! struct Status;
//!
//! impl Component for Status {
//!     fn render(&mut self, buffer: &mut Buffer) {
//!         ProgressWidget::new(0.75).label("Building").render(buffer.area, buffer);
//!     }
//! }
//! ```
pub use crossterm;
pub use ratatui;
pub use ratcn;
pub mod workspace;

/// Common component types. Use `widgets::List` for Ratatui's list and
/// `ratcn::List` for the interactive control.
pub mod prelude {
    pub use crate::{Component, crossterm, ratatui, ratcn, run, workspace, workspace::Scope};
    pub use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    pub use ratatui::{
        prelude::*,
        widgets::{self, Block, Paragraph},
    };
    pub use ratcn::{
        BarChartWidget, ButtonWidget, CanvasWidget, CheckboxWidget, CycleWidget, InputWidget,
        ListWidget, ProgressWidget, SelectWidget, TableWidget, TabsWidget, TextAreaWidget, Theme,
        ToasterWidget, TooltipWidget,
        runtime::{EventResult, Ratcn},
    };
}

use crossterm::event::Event;
use ratatui::{buffer::Buffer, layout::Rect};
use std::io::{self, BufRead, IsTerminal};

mod preview;

/// Source of the interactive starter used by `ratspace component new`.
#[doc(hidden)]
pub const STARTER: &str = include_str!("../examples/counter.rs");

/// One instance lives for the lifetime of one pane.
pub trait Component {
    /// Paint the entire pane. The origin is (0, 0), even in Space.
    fn render(&mut self, buffer: &mut Buffer);

    /// Handle pane-local input. Return true to redraw.
    fn event(&mut self, _event: Event) -> bool {
        false
    }

    /// Called about every two seconds while visible. Return true only if something changed.
    fn tick(&mut self) -> bool {
        false
    }
}

/// Run in a native pane, or preview in an interactive terminal with Ctrl+C to quit.
///
/// Ratspace owns the input and output pipes in a native pane. Use stderr for diagnostics.
pub fn run(mut component: impl Component) -> io::Result<()> {
    match std::env::var_os("RATSPACE_COMPONENT_PROTOCOL") {
        Some(version) if version == protocol::VERSION => {}
        Some(_) => return Err(io::Error::other("incompatible Ratspace component protocol")),
        None if io::stdin().is_terminal() && io::stdout().is_terminal() => {
            return preview::run(component);
        }
        None => return Err(io::Error::other("run in a terminal or a Ratspace pane")),
    }
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut buffer = Buffer::empty(Rect::default());
    let mut encoder = protocol::Encoder::default();
    let mut size = Rect::default();
    for line in io::stdin().lock().lines() {
        let redraw = match serde_json::from_str(&line?)? {
            protocol::Request::Input(Event::Resize(w, h)) => {
                size = protocol::area(w, h)?;
                component.event(Event::Resize(w, h));
                true
            }
            protocol::Request::Input(event) => component.event(event),
            protocol::Request::Tick => component.tick(),
        };
        if redraw && !size.is_empty() {
            buffer.resize(size);
            buffer.reset();
            component.render(&mut buffer);
            encoder.send(&mut output, &mut buffer)?;
        }
    }
    Ok(())
}

#[doc(hidden)]
pub mod protocol;
