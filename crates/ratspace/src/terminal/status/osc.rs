//! Observe only status sequences. fux-vt handles the original bytes but does
//! not expose unknown OSCs or progress reports through its Sink.
use super::{Kind, Report, State, Statuses, segment, valid_id};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD},
};
use clap::ValueEnum;

const ESC: u8 = 0x1b;
const BEL: u8 = 7;
const MAX_PAYLOAD: usize = 4096 - 3; // ESC ] and BEL
pub(in crate::terminal) const REPLY: &[u8] = b"\x1b]7501;?\x1b\\";

#[derive(Default)]
enum Phase {
    #[default]
    Ground,
    Escape,
    Osc,
    Terminator,
}

#[derive(Default)]
pub(super) struct Scanner {
    phase: Phase,
    payload: Vec<u8>,
}

impl Statuses {
    /// Stop at each feature query so replies stay ordered with VT queries.
    pub(in crate::terminal) fn scan(&mut self, bytes: &[u8]) -> Option<usize> {
        let mut i = 0;
        while i < bytes.len() {
            if matches!(self.scanner.phase, Phase::Ground) {
                i += memchr::memchr(ESC, &bytes[i..])? + 1;
                self.scanner.phase = Phase::Escape;
                continue;
            }
            let byte = bytes[i];
            i += 1;
            let scanner = &mut self.scanner;
            match (&scanner.phase, byte) {
                (Phase::Osc, BEL) | (Phase::Terminator, b'\\') => {
                    scanner.phase = Phase::Ground;
                    if byte != BEL && scanner.payload.len() == MAX_PAYLOAD {
                        continue;
                    }
                    match scanner.payload.as_slice() {
                        b"7501;?" => return Some(i),
                        payload if payload.starts_with(b"7501;") => {
                            if let Some(report) = parse(&payload[5..]) {
                                self.rich = true;
                                self.apply(report);
                            }
                        }
                        payload if !self.rich && payload.starts_with(b"9;4;") => {
                            if let Some(report) = progress(&payload[4..]) {
                                self.apply(report);
                            }
                        }
                        b"133;A" | [b'1', b'3', b'3', b';', b'A', b';', ..] => {
                            self.retain(|r| !matches!(r.state, State::Working | State::Blocked));
                        }
                        _ => {}
                    }
                }
                (Phase::Osc, ESC) => scanner.phase = Phase::Terminator,
                (_, ESC) => scanner.phase = Phase::Escape,
                (Phase::Escape | Phase::Terminator, b']') => {
                    scanner.payload.clear();
                    scanner.phase = Phase::Osc;
                }
                (Phase::Escape | Phase::Terminator, b'c') => {
                    scanner.phase = Phase::Ground;
                    self.retain(|_| false);
                    self.rich = false;
                }
                (Phase::Osc, 0x18 | 0x1a) => scanner.phase = Phase::Ground,
                // Avoid copying unrelated title, color and clipboard payloads.
                (Phase::Osc, _)
                    if scanner.payload.is_empty() && !matches!(byte, b'1' | b'7' | b'9') =>
                {
                    scanner.phase = Phase::Ground;
                }
                (Phase::Osc, _) if scanner.payload.len() < MAX_PAYLOAD => {
                    scanner.payload.push(byte)
                }
                _ => scanner.phase = Phase::Ground,
            }
        }
        None
    }
}

fn percent(value: &str) -> Option<u8> {
    value
        .parse()
        .ok()
        .filter(|n| *n <= 100 && value.bytes().all(|b| b.is_ascii_digit()))
}

fn progress(payload: &[u8]) -> Option<Report> {
    let mut parts = str::from_utf8(payload).ok()?.split(';');
    let mode = parts.next()?;
    let value = parts.next().unwrap_or_default();
    if parts.next().is_some() {
        return None;
    }
    let mut report = Report::new(match mode {
        "0" => State::Clear,
        "1" | "3" => State::Working,
        "2" => State::Error,
        "4" => State::Blocked,
        _ => return None,
    });
    if mode == "1" || (mode == "4" && !value.is_empty()) {
        report.progress = Some(percent(value)?);
    }
    Some(report)
}

fn decode(value: &str, limit: usize) -> Option<String> {
    if value.len() > limit.div_ceil(3) * 4 {
        return None;
    }
    let engine = if value.ends_with('=') {
        STANDARD
    } else {
        STANDARD_NO_PAD
    };
    let text = String::from_utf8(engine.decode(value).ok()?).ok()?;
    (text.len() <= limit && !text.contains(char::is_control)).then_some(text)
}

fn parse(payload: &[u8]) -> Option<Report> {
    let mut report = Report::new(State::Idle);
    let mut state = None;
    for pair in payload.split(|b| *b == b':') {
        let Some(eq) = pair.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = pair[..eq].trim_ascii();
        let value = pair[eq + 1..].trim_ascii();
        if key.len() > 16 {
            return None;
        }
        let Ok(key) = str::from_utf8(key) else {
            continue;
        };
        if !value
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_.,+/=-".contains(b))
        {
            if matches!(key, "id" | "msg" | "title") {
                return None;
            }
            continue;
        }
        let value = str::from_utf8(value).ok()?;
        match key {
            "state" => state = State::from_str(value, false).ok(),
            "id" => {
                if !valid_id(value) {
                    return None;
                }
                report.id = Some(value.into());
            }
            "app" if value.len() > 32 => return None,
            "app" => report.app = segment(value).then(|| value.into()),
            "kind" => report.kind = Kind::from_str(value, false).ok(),
            "progress" => report.progress = percent(value),
            "msg" => report.message = Some(decode(value, 2048)?),
            "title" => report.title = Some(decode(value, 192)?),
            _ => {}
        }
    }
    report.state = state?;
    if report.state != State::Blocked {
        report.kind = None;
    }
    if !matches!(report.state, State::Working | State::Blocked) {
        report.progress = None;
    }
    Some(report)
}
