//! Try `cargo run` in a terminal. Click or press Enter to count, Ctrl+C to exit.
use ratspace_component::prelude::*;

#[derive(Default)]
struct Counter {
    count: u64,
    ui: Ratcn<(), u64>,
}

impl Component for Counter {
    fn render(&mut self, buffer: &mut Buffer) {
        let [label, button] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(buffer.area);
        Paragraph::new(format!("Count {}", self.count))
            .cyan()
            .render(label, buffer);
        self.ui
            .render_into(buffer, button, &(), &Theme::default(), |ctx| {
                let add = ratcn::Button::new("Click or press Enter").on_press(|| 1);
                ctx.component("add", add, button);
            });
    }

    fn event(&mut self, event: Event) -> bool {
        match self.ui.handle_event(event, &()) {
            EventResult::Emit(amount) => self.count += amount,
            EventResult::Consumed => {}
            EventResult::Ignored => return false,
        }
        true
    }
}

fn main() -> std::io::Result<()> {
    run(Counter::default())
}
