//! Try `cargo run` in a terminal. Click or press Enter to count, Ctrl+C to exit.
use ratspace_component::{
    Component,
    crossterm::event::{Event, KeyCode, MouseButton, MouseEventKind},
    ratatui::{
        buffer::Buffer,
        style::Stylize,
        widgets::{Paragraph, Widget},
    },
};

#[derive(Default)]
struct Counter(u64);

impl Component for Counter {
    fn render(&mut self, buffer: &mut Buffer) {
        Paragraph::new(format!("Count {}\nClick or press Enter", self.0))
            .cyan()
            .render(buffer.area, buffer);
    }

    fn event(&mut self, event: Event) -> bool {
        let increment = match event {
            Event::Key(key) => key.code == KeyCode::Enter,
            Event::Mouse(mouse) => mouse.kind == MouseEventKind::Down(MouseButton::Left),
            _ => false,
        };
        if increment {
            self.0 += 1;
        }
        increment
    }
}

fn main() -> std::io::Result<()> {
    ratspace_component::run(Counter::default())
}
