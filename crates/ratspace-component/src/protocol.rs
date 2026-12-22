//! Version 1: newline-delimited JSON over stdin/stdout. Only styled text
//! crosses the process boundary, never PTY escape sequences.
use super::*;
use ratatui_core::style::Style;
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Read};
use unicode_width::UnicodeWidthStr;

pub const VERSION: &str = "1";
pub const TICK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
const MAX_FRAME: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub enum Request {
    Input(Event),
    Tick,
}

#[derive(Serialize, Deserialize)]
struct Frame {
    width: u16,
    height: u16,
    runs: Vec<Run>,
}

#[derive(Serialize, Deserialize)]
struct Run {
    x: u16,
    y: u16,
    text: String,
    style: Style,
}

pub(super) fn area(width: u16, height: u16) -> io::Result<Rect> {
    if width == 0 || height == 0 || u32::from(width) * u32::from(height) > 262_144 {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(Rect::new(0, 0, width, height))
}

pub fn write_frame(mut out: impl Write, buffer: &Buffer) -> io::Result<()> {
    let Rect { width, height, .. } = buffer.area;
    let mut runs: Vec<Run> = Vec::new();
    // Frames replace the previous buffer. Unpainted row tails are already blank
    // on the receiver, so a sparse widget needn't serialize a pane of spaces.
    area(width, height)?;
    let blank = ratatui::buffer::Cell::default();
    for (y, row) in buffer.content.chunks_exact(usize::from(width)).enumerate() {
        let Some(last) = row.iter().rposition(|cell| cell != &blank) else {
            continue;
        };
        let y = y as u16;
        let mut x = 0u16;
        while usize::from(x) <= last {
            let cell = &row[usize::from(x)];
            let style = cell.style();
            let symbol = cell.symbol();
            if let Some(run) = runs.last_mut().filter(|r| r.y == y && r.style == style) {
                run.text.push_str(symbol);
            } else {
                runs.push(Run {
                    x,
                    y,
                    text: symbol.to_owned(),
                    style,
                });
            }
            x = x.saturating_add(symbol.width().clamp(1, u16::MAX as usize) as u16);
        }
    }
    serde_json::to_writer(
        &mut out,
        &Frame {
            width,
            height,
            runs,
        },
    )?;
    out.write_all(b"\n")?;
    out.flush()
}

pub fn read_frame(reader: &mut impl BufRead) -> io::Result<Buffer> {
    let mut line = Vec::new();
    reader.take(MAX_FRAME + 1).read_until(b'\n', &mut line)?;
    if line.is_empty() {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    if line.len() as u64 > MAX_FRAME || !line.ends_with(b"\n") {
        return Err(ErrorKind::InvalidData.into());
    }
    let frame: Frame = serde_json::from_slice(&line)?;
    let mut buffer = Buffer::empty(area(frame.width, frame.height)?);
    for run in frame.runs {
        if run.x >= frame.width || run.y >= frame.height || run.text.chars().any(char::is_control) {
            return Err(ErrorKind::InvalidData.into());
        }
        buffer.set_stringn(
            run.x,
            run.y,
            run.text,
            usize::from(frame.width - run.x),
            run.style,
        );
    }
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    #[test]
    fn styled_wide_cells_round_trip() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 14, 2));
        buffer.set_string(1, 1, "a界b", Color::Green);
        buffer.set_string(5, 1, "!", Color::Red);
        let mut bytes = vec![];
        write_frame(&mut bytes, &buffer).unwrap();
        assert_eq!(read_frame(&mut bytes.as_slice()).unwrap(), buffer);
    }

    #[test]
    fn sparse_frame_omits_blank_rows_but_preserves_styled_spaces() {
        let mut buffer = Buffer::empty(Rect::new(0, 0, 100, 50));
        buffer.set_string(0, 0, "Hi", Color::Blue);
        buffer[(99, 49)].set_bg(Color::Red);
        let mut bytes = vec![];
        write_frame(&mut bytes, &buffer).unwrap();
        let frame: Frame = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(frame.runs.len(), 3);
        assert_eq!(frame.runs[0].text, "Hi");
        assert_eq!(read_frame(&mut bytes.as_slice()).unwrap(), buffer);
    }

    #[test]
    fn oversized_or_partial_frame_is_rejected() {
        assert!(read_frame(&mut &b"{\"width\":65535,\"height\":65535,\"runs\":[]}\n"[..]).is_err());
        assert!(read_frame(&mut &b"{}"[..]).is_err());
    }
}
