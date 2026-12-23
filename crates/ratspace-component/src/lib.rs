//! Write a Ratspace component as a standalone executable.
//! Implement [`Component`] and call [`run`]. The host supplies input and a
//! pane-local cell grid. Standard input and output belong to the protocol.
pub use crossterm;
pub use ratatui;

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
