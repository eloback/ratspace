pub(crate) mod buffer;

pub mod input;
pub mod pty;

use anyhow::{Context, Result};
use fux_vt::{Parser, Screen, Sink, Size, keys::encode::KeyMode};

/// Emulates the VT screen used by the shell running in Ratspace.
pub struct Terminal {
    emulator: Parser,
    scroll_offset: usize,
}

impl Terminal {
    /// Creates an empty VT screen with the given column and row counts.
    pub fn new(cols: u16, rows: u16) -> Result<Self> {
        let size = Size::new(rows.max(1), cols.max(1)).context("make terminal size")?;
        let emulator = Parser::with_options(size, 8 * 1024 * 1024, fux_vt::Options::default())
            .context("create terminal emulator")?;
        Ok(Self {
            emulator,
            scroll_offset: 0,
        })
    }

    /// Returns the current emulated screen for rendering.
    pub fn screen(&self) -> &Screen {
        self.emulator.screen()
    }

    pub(crate) fn scroll_offset(&self) -> usize {
        self.scroll_offset.min(self.screen().history_len())
    }

    pub(crate) fn scroll(&mut self, lines: isize) {
        self.scroll_offset = self
            .scroll_offset
            .saturating_add_signed(lines)
            .min(self.screen().history_len());
    }

    pub(crate) fn scroll_to_bottom(&mut self) -> bool {
        std::mem::take(&mut self.scroll_offset) != 0
    }

    /// Parses shell output and returns any terminal query replies.
    pub fn process_output(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        let history_before = self.screen().history_numbers().end;
        let mut sink = ReplySink::default();
        let mut remaining = bytes;
        while !remaining.is_empty() || self.emulator.has_work_left() {
            let Some((consumed, _)) = self.emulator.process_until_stop(remaining, &mut sink) else {
                break;
            };
            remaining = remaining
                .get(consumed..)
                .context("terminal parser consumed beyond output")?;
            if consumed == 0 && !self.emulator.has_work_left() {
                break;
            }
        }
        if self.scroll_offset > 0 {
            let added = self
                .screen()
                .history_numbers()
                .end
                .saturating_sub(history_before) as usize;
            self.scroll_offset = self
                .scroll_offset
                .saturating_add(added)
                .min(self.screen().history_len());
        }
        Ok(sink.replies)
    }

    /// Resizes the VT screen and returns an optional in-band resize report.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<Option<Vec<u8>>> {
        let size = Size::new(rows.max(1), cols.max(1)).context("make terminal size")?;
        self.emulator
            .resize(size)
            .context("resize terminal emulator")?;
        Ok(self.emulator.resize_report())
    }

    /// Returns the key encoding mode requested by the running program.
    pub fn key_mode(&self) -> KeyMode {
        self.emulator.screen().key_mode()
    }
}

#[derive(Default)]
struct ReplySink {
    replies: Vec<u8>,
}

impl Sink for ReplySink {
    fn reply(&mut self, bytes: &[u8]) {
        self.replies.extend_from_slice(bytes);
    }
}
