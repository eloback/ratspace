//! Repaints a terminal from the daemon's copy of its screen, for a client
//! that attaches to it: history, the screen, the alternate screen, modes,
//! the keyboard protocol, the cursor and program statuses.
use fux_vt::{Attributes, Mode, Rows, keys::encode::KeyMode};

use crate::terminal::Terminal;

/// Bytes that bring a client's emulator to the state of `terminal`.
pub(crate) fn repaint(terminal: &Terminal) -> Vec<u8> {
    let screen = terminal.screen();
    // Reset the pen, clear the screen and the scrollback, home the cursor.
    let mut out = b"\x1b[0m\x1b[2J\x1b[3J\x1b[H".to_vec();
    let alternate = screen.mode(Mode::AlternateScreen);
    paint(screen.main_rows(), &mut out);
    if alternate {
        // Leave the main screen's cursor where leaving the alternate screen
        // puts it back.
        let main = terminal.probe(b"\x1b[?1049l");
        let (row, col) = main.screen().cursor_position();
        out.extend_from_slice(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
        out.extend_from_slice(b"\x1b[?1049h\x1b[H\x1b[2J");
        let rows = screen.alternate_rows();
        let window = screen.size().rows() as usize;
        let skip = rows.len().saturating_sub(window);
        paint_from(rows, skip, &mut out);
    }
    for mode in Mode::ALL {
        let (private, number) = mode.number();
        // Screens are switched above; margins, origin and the cursor's saved
        // state aren't kept; DECAWM and DECTCEM come last.
        if matches!(number, 6 | 7 | 25 | 47 | 69 | 1047 | 1048 | 1049) || !screen.mode(mode) {
            continue;
        }
        if mode.number() == (true, 2027) || mode.number() == (true, 8) {
            continue;
        }
        let prefix = if private { "?" } else { "" };
        out.extend_from_slice(format!("\x1b[{prefix}{number}h").as_bytes());
    }
    match screen.key_mode() {
        KeyMode::Kitty { .. } => {
            let flags = screen.kitty_keyboard_flags();
            out.extend_from_slice(format!("\x1b[={flags};1u").as_bytes());
        }
        KeyMode::Legacy {
            other_keys: Some(level),
            ..
        } => {
            let level = match level {
                fux_vt::keys::encode::OtherKeysLevel::Usual => 1,
                fux_vt::keys::encode::OtherKeysLevel::All => 2,
                fux_vt::keys::encode::OtherKeysLevel::Unmodified => 3,
            };
            out.extend_from_slice(format!("\x1b[>4;{level}m").as_bytes());
        }
        KeyMode::Legacy { .. } => {}
    }
    let shape = screen.cursor_shape().number();
    if shape != 7 {
        out.extend_from_slice(format!("\x1b[{shape} q").as_bytes());
    }
    let (row, col) = screen.cursor_position();
    out.extend_from_slice(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
    if screen.pending_wrap() {
        // Print the last glyph again, so the next one wraps as it would have.
        let window = screen.window();
        let wide = col > 0
            && window
                .cell(row, col)
                .is_some_and(|c| c.is_wide_continuation());
        let at = if wide { col - 1 } else { col };
        if let Some(cell) = window.cell(row, at) {
            out.extend_from_slice(format!("\x1b[{};{}H", row + 1, at + 1).as_bytes());
            cell.attributes()
                .write_sgr_change(Attributes::default(), &mut out, true);
            out.extend_from_slice(cell.shown().as_bytes());
            out.extend_from_slice(b"\x1b[0m");
        }
    }
    // The pen and character set: what the next glyph printed would be.
    let probe = terminal.probe(b"\x1b7\x1b[1;1Hq");
    if let Some(cell) = probe.screen().window().cell(0, 0) {
        cell.attributes()
            .write_sgr_change(Attributes::default(), &mut out, true);
        if cell.contents() != "q" {
            out.extend_from_slice(b"\x1b(0");
        }
    }
    if !screen.mode(Mode::Autowrap) {
        out.extend_from_slice(b"\x1b[?7l");
    }
    if !screen.mode(Mode::ShowCursor) {
        out.extend_from_slice(b"\x1b[?25l");
    }
    // Program statuses: the client's own records start empty.
    out.extend_from_slice(b"\x1b]7501;state=clear\x07");
    for (report, _) in terminal.statuses.records() {
        out.extend_from_slice(&report.to_osc());
    }
    out
}

fn paint(rows: Rows<'_>, out: &mut Vec<u8>) {
    paint_from(rows, 0, out);
}

/// Writes rows as text and SGR changes, joining soft-wrapped rows by
/// autowrap and ending the others with CR LF.
fn paint_from(rows: Rows<'_>, skip: usize, out: &mut Vec<u8>) {
    let mut first = true;
    let mut joined = false;
    for row in rows.skip(skip) {
        if !first && !joined {
            out.extend_from_slice(b"\r\n");
        }
        first = false;
        joined = row.continues();
        let mut pen = Attributes::default();
        // Trailing blanks in the default rendition are left out, except
        // where the row goes on in the next.
        let mut end = row.stored_len();
        if !joined {
            while end > 0
                && row.cell(end - 1).is_some_and(|c| {
                    c.contents().is_empty() && c.attributes() == Attributes::default()
                })
            {
                end -= 1;
            }
        } else {
            end = row.len();
        }
        for col in 0..end {
            let Some(cell) = row.cell(col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let attributes = cell.attributes();
            if attributes != pen {
                attributes.write_sgr_change(pen, out, true);
                pen = attributes;
            }
            out.extend_from_slice(cell.shown().as_bytes());
        }
        if pen != Attributes::default() {
            out.extend_from_slice(b"\x1b[0m");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replay(bytes: &[u8], cols: u16, rows: u16) -> Terminal {
        let mut terminal = Terminal::new(cols, rows).unwrap();
        terminal.process_output(bytes).unwrap();
        terminal
    }

    fn text(terminal: &Terminal) -> Vec<String> {
        let screen = terminal.screen();
        screen
            .rows()
            .map(|row| {
                (0..row.len())
                    .filter_map(|c| row.cell(c))
                    .filter(|c| !c.is_wide_continuation())
                    .map(|c| c.shown().to_owned())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    #[test]
    fn repaints_history_screen_styles_and_cursor() {
        let mut source = String::new();
        for n in 0..30 {
            source.push_str(&format!("line {n}\r\n"));
        }
        source.push_str("\x1b[1;31mred\x1b[0m and a long line that wraps around the edge");
        let original = replay(source.as_bytes(), 20, 6);
        let copy = replay(&repaint(&original), 20, 6);
        assert_eq!(text(&copy), text(&original));
        assert_eq!(
            copy.screen().cursor_position(),
            original.screen().cursor_position()
        );
        let style = |t: &Terminal| {
            t.screen()
                .rows()
                .find_map(|row| {
                    (0..row.len())
                        .filter_map(|c| row.cell(c))
                        .find(|c| c.contents() == "r")
                        .map(|c| c.attributes())
                })
                .unwrap()
        };
        assert_ne!(style(&original), Attributes::default());
        assert_eq!(style(&copy), style(&original));
    }

    #[test]
    fn repaints_the_alternate_screen_and_modes() {
        let original = replay(
            b"shell prompt\r\n\x1b[?1049h\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[5;3Hfull screen app\x1b[?25l",
            30,
            8,
        );
        let copy = replay(&repaint(&original), 30, 8);
        assert!(copy.screen().mode(Mode::AlternateScreen));
        assert!(copy.screen().mode(Mode::BracketedPaste));
        assert!(copy.screen().mode(Mode::MouseButtonMotion));
        assert!(copy.screen().mode(Mode::MouseSgr));
        assert!(!copy.screen().mode(Mode::ShowCursor));
        assert_eq!(
            copy.screen().cursor_position(),
            original.screen().cursor_position()
        );
        assert_eq!(text(&copy), text(&original));
        let main = |t: &Terminal| {
            t.screen()
                .main_rows()
                .next()
                .map(|r| r.cell(0).map(|c| c.shown().to_owned()))
        };
        assert_eq!(main(&copy), main(&original));
    }

    /// Feeds the same bytes after the original and after its repaint.
    fn after(source: &[u8], next: &[u8], cols: u16, rows: u16) -> (Terminal, Terminal) {
        let mut original = replay(source, cols, rows);
        let mut copy = replay(&repaint(&original), cols, rows);
        original.process_output(next).unwrap();
        copy.process_output(next).unwrap();
        (original, copy)
    }

    #[test]
    fn leaving_the_alternate_screen_restores_the_main_cursor() {
        let (original, copy) = after(b"$ \x1b[?1049h\x1b[5;5Happ", b"\x1b[?1049lX", 20, 8);
        assert_eq!(
            copy.screen().cursor_position(),
            original.screen().cursor_position()
        );
        assert_eq!(text(&copy), text(&original));
    }

    #[test]
    fn keeps_a_pending_wrap_the_pen_and_the_character_set() {
        let (original, copy) = after(b"abcdefghij", b"X", 10, 4);
        assert_eq!(text(&copy), text(&original));
        let (original, copy) = after(b"\x1b[31mred", b"m", 10, 4);
        let cell = |t: &Terminal| t.screen().window().cell(0, 3).unwrap().attributes();
        assert_eq!(cell(&copy), cell(&original));
        let (original, copy) = after(b"\x1b(0", b"qqq", 10, 4);
        assert_eq!(text(&copy), text(&original));
        assert_eq!(text(&copy)[0], "───");
    }

    #[test]
    fn repaints_program_statuses() {
        let original = replay(b"\x1b]7501;state=working:id=build:progress=40\x07", 20, 4);
        let copy = replay(&repaint(&original), 20, 4);
        let records = |t: &Terminal| {
            t.statuses
                .records()
                .map(|(r, _)| (r.state, r.id.clone(), r.progress))
                .collect::<Vec<_>>()
        };
        assert_eq!(records(&copy), records(&original));
        assert_eq!(records(&copy).len(), 1);
    }
}
