//! Interactive development without a running compositor.
use super::Component;
use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyModifiers,
    },
    execute,
};
use std::{io, time::Instant};

struct Preview;

impl Drop for Preview {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            DisableMouseCapture,
            DisableFocusChange,
            DisableBracketedPaste
        );
        ratatui::restore();
    }
}

pub(super) fn run(mut component: impl Component) -> io::Result<()> {
    let _guard = Preview;
    let mut terminal = ratatui::try_init()?;
    execute!(
        io::stdout(),
        EnableMouseCapture,
        EnableFocusChange,
        EnableBracketedPaste
    )?;
    let size = terminal.size()?;
    component.event(Event::Resize(size.width, size.height));
    component.event(Event::FocusGained);
    let mut redraw = true;
    let mut next_tick = Instant::now() + super::protocol::TICK_INTERVAL;
    loop {
        if redraw {
            terminal.draw(|frame| component.render(frame.buffer_mut()))?;
            redraw = false;
        }
        if event::poll(next_tick.saturating_duration_since(Instant::now()))? {
            let input = event::read()?;
            if let Event::Key(key) = &input
                && key.code == KeyCode::Char('c')
                && key.modifiers == KeyModifiers::CONTROL
            {
                return Ok(());
            }
            let resized = matches!(input, Event::Resize(..));
            redraw = component.event(input) || resized;
        }
        if Instant::now() >= next_tick {
            redraw |= component.tick();
            next_tick = Instant::now() + super::protocol::TICK_INTERVAL;
        }
    }
}
