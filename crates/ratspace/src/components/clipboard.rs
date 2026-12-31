//! Search recent copies and keep the selection stable as new copies arrive.
use super::{
    images,
    monitor::{BLUE, MUTED, PANEL, SELECTED, TEXT},
};
use crossterm::event::KeyEventKind;
use ratspace_component::prelude::*;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
struct Entry {
    id: String,
    text: String,
    /// Set for images.
    mime: Option<String>,
    #[serde(skip)]
    searchable: String,
}

#[derive(Default)]
struct Clipboard {
    revision: Option<[u64; 2]>,
    entries: Vec<Entry>,
    matches: Vec<usize>,
    query: String,
    selected: usize,
    offset: usize,
    visible: usize,
    list: Rect,
    /// The last image read, and the entry it belongs to.
    preview: Option<(String, Option<images::Image>)>,
    error: Option<String>,
}

fn load_entries() -> anyhow::Result<Vec<Entry>> {
    let entries = workspace::call("clipboard.list", &json!({}))?;
    Ok(serde_json::from_value(entries)?)
}

fn load_image(id: &str) -> anyhow::Result<images::Image> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let image = workspace::call("clipboard.read", &json!({"id": id}))?;
    let bytes = STANDARD.decode(image["data"].as_str().unwrap_or_default())?;
    let image = images::read(std::io::Cursor::new(bytes))?;
    Ok(images::prepare(&image, None))
}

fn missing_from_history(id: &str) -> bool {
    let Ok(entries) = load_entries() else {
        return false;
    };
    entries.iter().all(|entry| entry.id != id)
}

pub(super) fn run() -> anyhow::Result<()> {
    let mut menu = Clipboard::default();
    menu.refresh()?;
    menu.load_preview();
    ratspace_component::run(menu)?;
    Ok(())
}

fn one_line(text: &str) -> String {
    let printable = text.replace(|c: char| c.is_control() && !c.is_whitespace(), "");
    printable.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Clipboard {
    fn refresh(&mut self) -> anyhow::Result<bool> {
        #[derive(Deserialize)]
        struct Update {
            revision: [u64; 2],
            entries: Vec<Entry>,
        }

        let result = workspace::call("clipboard.list", &json!({"if_revision": self.revision}))?;
        let Some(update) = serde_json::from_value::<Option<Update>>(result)? else {
            return Ok(false);
        };
        self.revision = Some(update.revision);
        self.replace_entries(update.entries);
        Ok(true)
    }

    fn replace_entries(&mut self, mut entries: Vec<Entry>) {
        let selected = self
            .choices()
            .nth(self.selected)
            .map(|entry| entry.id.clone());
        for entry in &mut entries {
            entry.text = one_line(&entry.text);
            entry.searchable = entry.text.to_lowercase();
        }
        self.entries = entries;
        self.refilter();
        let index = self
            .choices()
            .position(|entry| Some(&entry.id) == selected.as_ref());
        self.selected =
            index.unwrap_or_else(|| self.selected.min(self.matches.len().saturating_sub(1)));
        self.offset = self
            .offset
            .min(self.matches.len().saturating_sub(self.visible));
    }

    fn refilter(&mut self) {
        let words: Vec<_> = self.query.split_whitespace().collect();
        self.matches.clear();
        for (index, entry) in self.entries.iter().enumerate() {
            if words.iter().all(|word| entry.searchable.contains(*word)) {
                self.matches.push(index);
            }
        }
    }

    fn choices(&self) -> impl Iterator<Item = &Entry> {
        self.matches.iter().map(|&index| &self.entries[index])
    }

    fn selected_image(&self) -> Option<&str> {
        let entry = self.choices().nth(self.selected)?;
        entry.mime.as_ref().map(|_| entry.id.as_str())
    }

    /// Returns true when there is a new image to show.
    fn load_preview(&mut self) -> bool {
        let Some(id) = self.selected_image() else {
            return false;
        };
        if self.preview.as_ref().is_some_and(|(shown, _)| shown == id) {
            return false;
        }
        let id = id.to_owned();
        let image = load_image(&id).ok();
        self.preview = Some((id, image));
        true
    }

    fn render_preview(&self, area: Rect, buf: &mut Buffer) {
        let shown = self.preview.as_ref();
        let shown = shown.filter(|(id, _)| self.selected_image() == Some(id));
        match shown {
            Some((_, Some(image))) => images::draw(image, area),
            Some((_, None)) => Line::from("No preview")
                .fg(MUTED)
                .centered()
                .render(area, buf),
            None => {}
        }
    }

    fn choose(&mut self) {
        let Some(entry) = self.choices().nth(self.selected) else {
            return;
        };
        match workspace::call("clipboard.select", &json!({"id": entry.id})) {
            Ok(_) => std::process::exit(0),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn delete(&mut self) {
        let Some(entry) = self.choices().nth(self.selected) else {
            return;
        };
        let id = entry.id.clone();
        match workspace::call("clipboard.delete", &json!({"id": id})) {
            Ok(_) => self.remove(&id),
            Err(_) if missing_from_history(&id) => self.remove(&id),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn remove(&mut self, id: &str) {
        self.entries.retain(|entry| entry.id != id);
        self.refilter();
        let count = self.matches.len();
        self.selected = self.selected.min(count.saturating_sub(1));
        self.offset = self.offset.min(count.saturating_sub(self.visible));
    }

    fn render_entries(&mut self, area: Rect, buf: &mut Buffer) {
        self.list = area;
        self.visible = usize::from(area.height);
        self.offset = self
            .offset
            .min(self.selected)
            .min(self.matches.len().saturating_sub(self.visible))
            .max((self.selected + 1).saturating_sub(self.visible));
        let entries = self.choices().enumerate().skip(self.offset);

        for (line, (index, entry)) in area.rows().zip(entries) {
            let (color, background) = if index == self.selected {
                (BLUE, SELECTED)
            } else {
                (TEXT, PANEL)
            };

            Line::from(format!(" {}", entry.text))
                .fg(color)
                .bg(background)
                .render(line, buf);
        }
    }
}

impl Component for Clipboard {
    fn tick(&mut self) -> bool {
        // Retry transient errors on the next visible tick, keeping the current list usable.
        let changed = self.refresh().unwrap_or(false);
        if changed {
            self.load_preview();
        }
        changed
    }

    fn render(&mut self, buf: &mut Buffer) {
        buf.set_style(buf.area, Style::default().bg(PANEL).fg(TEXT));
        let [search, list, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(buf.area);

        Line::from(format!(" {}▏", self.query))
            .fg(BLUE)
            .render(search, buf);

        let list = if self.selected_image().is_none() || list.width < 24 || list.height < 4 {
            list
        } else {
            let direction = if list.width >= 60 {
                Direction::Horizontal
            } else {
                Direction::Vertical
            };
            let [list, preview] = Layout::new(direction, [Constraint::Fill(1); 2])
                .spacing(1)
                .areas(list);
            self.render_preview(preview, buf);
            list
        };
        self.render_entries(list, buf);

        if self.matches.is_empty() {
            let message = if self.entries.is_empty() {
                " Nothing copied yet"
            } else {
                " No matches"
            };

            Line::from(message).fg(MUTED).render(list, buf);
        }

        Line::from(
            self.error
                .as_deref()
                .unwrap_or(" Type to filter   ↵ Copy   Del Delete   Esc Cancel"),
        )
        .fg(MUTED)
        .render(footer, buf);
    }

    fn event(&mut self, event: Event) -> bool {
        // Held keys skip over images. The preview appears on release.
        let mut held = false;
        if let Event::Key(key) = &event {
            held = key.kind == KeyEventKind::Repeat;
            match key.kind {
                KeyEventKind::Release => return self.load_preview(),
                KeyEventKind::Repeat if key.code == KeyCode::Delete => return false,
                _ => {}
            }
        }
        let last = self.matches.len().saturating_sub(1);
        self.error = None;
        match event {
            Event::Key(key) => match key.code {
                KeyCode::Esc => std::process::exit(0),
                KeyCode::Up => self.selected = self.selected.saturating_sub(1),
                KeyCode::Down | KeyCode::Tab => self.selected = (self.selected + 1).min(last),
                KeyCode::Enter => self.choose(),
                KeyCode::Delete => self.delete(),
                KeyCode::Backspace => {
                    self.query.pop();
                    self.refilter();
                    self.selected = 0;
                }
                KeyCode::Char(c) if self.query.len() < 96 => {
                    self.query.extend(c.to_lowercase());
                    self.refilter();
                    self.selected = 0;
                }
                _ => return false,
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::Down(MouseButton::Left)
                    if self.list.contains(Position::new(mouse.column, mouse.row)) =>
                {
                    self.selected = self.offset + usize::from(mouse.row - self.list.y);
                    self.choose();
                    self.selected = self.selected.min(last);
                }
                MouseEventKind::ScrollUp => self.selected = self.selected.saturating_sub(1),
                MouseEventKind::ScrollDown => self.selected = (self.selected + 1).min(last),
                _ => return false,
            },
            _ => return false,
        }
        if !held {
            self.load_preview();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu<const N: usize>(texts: [&str; N]) -> Clipboard {
        let mut picker = Clipboard::default();
        picker.replace_entries(
            texts
                .map(|text| Entry {
                    id: text.into(),
                    text: text.into(),
                    mime: None,
                    searchable: String::new(),
                })
                .into(),
        );
        picker
    }

    fn press(menu: &mut Clipboard, code: KeyCode) {
        assert!(menu.event(Event::Key(code.into())));
    }

    fn rendered(menu: &mut Clipboard, width: u16, height: u16) -> Vec<String> {
        let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
        menu.render(&mut buffer);
        buffer
            .content
            .chunks(usize::from(width).max(1))
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .map(|row| row.trim_end().to_owned())
            .collect()
    }

    #[test]
    fn a_new_copy_keeps_the_filtered_selection() {
        let mut picker = menu(["cargo check", "cargo test"]);
        press(&mut picker, KeyCode::Char('c'));
        press(&mut picker, KeyCode::Down);
        picker.replace_entries(menu(["other", "cargo fmt", "cargo check", "cargo test"]).entries);
        assert_eq!(picker.query, "c");
        assert_eq!(picker.matches.len(), 3);
        assert_eq!(
            picker.choices().nth(picker.selected).unwrap().text,
            "cargo test"
        );
    }

    #[test]
    fn one_line_collapses_whitespace_and_removes_control_characters() {
        assert_eq!(
            one_line("  fn main() {\r\n\trun();\n}\n"),
            "fn main() { run(); }"
        );
        assert_eq!(one_line("a\0b \u{1b} c\u{7f}"), "ab c");
        assert_eq!(one_line("\u{1b}\0"), "");
    }

    #[test]
    fn selected_entry_stays_visible_between_the_query_and_footer() {
        let mut menu = menu(["one", "two", "three", "four"]);
        let footer = " Type to filter";
        assert_eq!(rendered(&mut menu, 16, 4), [" ▏", " one", " two", footer]);
        menu.selected = 3;
        assert_eq!(
            rendered(&mut menu, 16, 4),
            [" ▏", " three", " four", footer]
        );
        menu.selected = 2;
        assert_eq!(
            rendered(&mut menu, 16, 4),
            [" ▏", " three", " four", footer]
        );
        for (width, height) in [(0, 0), (1, 1), (16, 2), (1, 3)] {
            rendered(&mut menu, width, height);
        }
    }
    #[test]
    fn typing_filters_without_case_and_keeps_the_newest_first() {
        let mut menu = menu(["Cargo test", "git log", "cargo build"]);
        press(&mut menu, KeyCode::Down);
        for c in "CARGO".chars() {
            press(&mut menu, KeyCode::Char(c));
        }
        let found: Vec<_> = menu.choices().map(|entry| entry.text.as_str()).collect();
        assert_eq!(found, ["Cargo test", "cargo build"]);
        assert_eq!(menu.selected, 0);
        press(&mut menu, KeyCode::Char('x'));
        assert_eq!(menu.choices().count(), 0);
        press(&mut menu, KeyCode::Down);
        assert_eq!(menu.selected, 0);
        press(&mut menu, KeyCode::Backspace);
        assert_eq!(menu.choices().count(), 2);
    }

    #[test]
    fn filter_matches_every_word_in_any_order() {
        let mut menu = menu(["cargo build --release", "cargo test", "Build the cargo"]);
        for c in " build  cargo ".chars() {
            press(&mut menu, KeyCode::Char(c));
        }
        let found: Vec<_> = menu.choices().map(|entry| entry.text.as_str()).collect();
        assert_eq!(found, ["cargo build --release", "Build the cargo"]);
    }

    #[test]
    fn keys_wheel_and_clicks_stay_on_the_entries() {
        let mut menu = menu(["one", "two", "three"]);
        rendered(&mut menu, 16, 8);
        let mouse = |kind, row| {
            Event::Mouse(MouseEvent {
                kind,
                column: 0,
                row,
                modifiers: KeyModifiers::NONE,
            })
        };
        let click = MouseEventKind::Down(MouseButton::Left);
        press(&mut menu, KeyCode::Up);
        assert_eq!(menu.selected, 0);
        for _ in 0..4 {
            press(&mut menu, KeyCode::Down);
        }
        assert_eq!(menu.selected, 2);
        assert!(menu.event(mouse(MouseEventKind::ScrollUp, 1)));
        assert_eq!(menu.selected, 1);
        assert!(menu.event(mouse(click, 1)));
        assert_eq!(menu.selected, 0);
        assert!(menu.event(mouse(click, 5)));
        assert_eq!(menu.selected, 2);
        for row in [0, 7] {
            assert!(!menu.event(mouse(click, row)));
        }
    }

    #[test]
    fn a_selected_image_is_shown_beside_or_below_the_list() {
        let mut menu = menu(["one", "two", "three", "four"]);
        menu.entries[1].mime = Some("image/png".into());
        rendered(&mut menu, 80, 10);
        assert_eq!(menu.list, Rect::new(0, 1, 80, 8));
        press(&mut menu, KeyCode::Down);
        assert!(
            rendered(&mut menu, 80, 10)[1..9]
                .concat()
                .contains("No preview")
        );
        assert_eq!((menu.list.height, menu.list.width < 41), (8, true));
        rendered(&mut menu, 30, 10);
        assert_eq!((menu.list.height < 5, menu.list.width), (true, 30));
        for (width, height) in [(0, 0), (24, 6), (60, 3)] {
            rendered(&mut menu, width, height);
        }
        let click = |column| {
            Event::Mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row: 1,
                modifiers: KeyModifiers::NONE,
            })
        };
        rendered(&mut menu, 80, 10);
        assert!(!menu.event(click(70)));
        assert!(menu.event(click(0)));
        assert_eq!(menu.selected, 0);
    }

    #[test]
    fn removing_entries_keeps_the_filter_and_fills_the_list() {
        let mut menu = menu(["a1", "b", "a2", "a3", "a4"]);
        press(&mut menu, KeyCode::Char('a'));
        menu.selected = 3;
        let footer = " Type to filter";
        assert_eq!(rendered(&mut menu, 16, 4), [" a▏", " a3", " a4", footer]);
        menu.remove("a4");
        assert_eq!(menu.selected, 2);
        assert_eq!(rendered(&mut menu, 16, 4), [" a▏", " a2", " a3", footer]);
        menu.selected = 0;
        menu.remove("a1");
        assert_eq!(menu.selected, 0);
        assert_eq!(rendered(&mut menu, 16, 4), [" a▏", " a2", " a3", footer]);
        menu.remove("a2");
        menu.remove("a3");
        assert_eq!(
            rendered(&mut menu, 16, 4),
            [" a▏", " No matches", "", footer]
        );
        assert_eq!(menu.entries.len(), 1);
    }

    #[test]
    fn empty_list_explains_whether_the_history_or_the_filter_is_empty() {
        let mut menu = menu(["one"]);
        press(&mut menu, KeyCode::Char('x'));
        assert_eq!(rendered(&mut menu, 24, 4)[1..3], [" No matches", ""]);
        press(&mut menu, KeyCode::Backspace);
        assert_eq!(rendered(&mut menu, 24, 4)[1..3], [" one", ""]);
        menu.remove("one");
        assert_eq!(
            rendered(&mut menu, 24, 4)[1..3],
            [" Nothing copied yet", ""]
        );
        for (width, height) in [(0, 0), (1, 1), (24, 2), (1, 3)] {
            rendered(&mut menu, width, height);
        }
    }

    #[test]
    fn failed_delete_keeps_the_entry_and_shows_the_error() {
        let mut menu = menu(["one"]);
        press(&mut menu, KeyCode::Delete);
        assert!(menu.error.is_some());
        assert_eq!(menu.entries.len(), 1);
    }

    #[test]
    fn held_keys_move_the_selection_but_do_not_delete() {
        let mut menu = menu(["one", "two"]);
        let held = |code| {
            Event::Key(KeyEvent {
                kind: KeyEventKind::Repeat,
                ..KeyEvent::from(code)
            })
        };
        assert!(menu.event(held(KeyCode::Down)));
        assert_eq!(menu.selected, 1);
        press(&mut menu, KeyCode::Delete);
        let error = menu.error.clone();
        assert!(error.is_some());
        assert!(!menu.event(held(KeyCode::Delete)));
        assert_eq!(menu.error, error);
    }

    #[test]
    fn failed_copy_shows_its_error_until_the_next_key() {
        let mut menu = menu(["one"]);
        press(&mut menu, KeyCode::Enter);
        let error = menu.error.clone().unwrap();
        assert_eq!(rendered(&mut menu, 200, 3)[2], error);
        press(&mut menu, KeyCode::Up);
        assert!(rendered(&mut menu, 200, 3)[2].starts_with(" Type to filter"));
        press(&mut menu, KeyCode::Char('x'));
        press(&mut menu, KeyCode::Enter);
        assert!(menu.error.is_none());
    }
}
