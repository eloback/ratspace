//! The host protocol: length-prefixed frames over a Unix socket, or over
//! `ssh machine ratspace host bridge`. A frame is a little-endian u32 length,
//! a tag byte and its payload: a JSON message, or terminal bytes.
use std::{
    collections::HashMap,
    io::{self, Read, Write},
};

use serde::{Deserialize, Serialize};

/// Bumped on any incompatible change; both ends must agree.
pub(crate) const VERSION: u32 = 3;
const MAX_FRAME: usize = 8 << 20;
const TAG_MESSAGE: u8 = 1;
const TAG_OUTPUT: u8 = 2;
const TAG_INPUT: u8 = 3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Message {
    /// First message from a client. Without `keep`, the client's terminals
    /// end when it disconnects.
    Hello {
        version: u32,
        #[serde(default = "yes")]
        keep: bool,
        /// Which compositor session this is, kept across its restarts: it
        /// may hang up terminals it created that nobody shows.
        #[serde(default)]
        origin: Option<String>,
    },
    /// The daemon's answer to Hello.
    Welcome {
        version: u32,
        host: String,
        #[serde(default)]
        home: Option<String>,
        /// This run of the daemon: terminal IDs are its own.
        #[serde(default)]
        instance: Option<String>,
    },
    /// Start a terminal. An empty argv is the user's login shell; a cwd
    /// starting with "~" is relative to the daemon's home directory.
    Create {
        req: u64,
        argv: Vec<String>,
        cwd: String,
        env: HashMap<String, String>,
        cols: u16,
        rows: u16,
    },
    /// Take over a running terminal; the daemon repaints it.
    Attach {
        req: u64,
        term: u64,
        cols: u16,
        rows: u16,
    },
    /// The terminal of a Create or Attach, now attached to this client.
    Ready {
        req: u64,
        term: u64,
        pid: Option<u32>,
    },
    Failed {
        req: u64,
        message: String,
    },
    Resize {
        term: u64,
        cols: u16,
        rows: u16,
    },
    /// Hang up a terminal's program.
    Kill {
        term: u64,
    },
    /// Stop receiving a terminal's output; it keeps running.
    Detach {
        term: u64,
    },
    /// Output of a terminal the client has consumed. The daemon sends a
    /// terminal's output only while little enough of it is unacknowledged,
    /// so a busy pane slows its own program down, and nothing else.
    Ack {
        term: u64,
        bytes: u64,
    },
    /// Change whether the client's terminals outlive it.
    Keep {
        keep: bool,
    },
    /// Start a graphical app for a terminal's pane: `ratspace launch` in
    /// the terminal asks its daemon, which passes it on to the client the
    /// terminal is attached to (with `req` 0).
    Launch {
        req: u64,
        term: u64,
        argv: Vec<String>,
        cwd: String,
    },
    /// The request was handled.
    Done {
        req: u64,
    },
    /// Another client attached the terminal.
    Detached {
        term: u64,
    },
    Exited {
        term: u64,
        code: Option<u32>,
    },
    /// What runs in a terminal, sent when it changes.
    Info {
        term: u64,
        foreground: Option<u32>,
        cwd: Option<String>,
        command: Option<String>,
    },
    List {
        req: u64,
    },
    Terms {
        req: u64,
        terms: Vec<TermSummary>,
    },
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct TermSummary {
    pub term: u64,
    pub pid: Option<u32>,
    pub attached: bool,
    /// Created by a client with the asking client's origin.
    #[serde(default)]
    pub mine: bool,
    pub exited: bool,
    pub cwd: Option<String>,
    pub command: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Frame {
    Message(Message),
    Output(u64, Vec<u8>),
    Input(u64, Vec<u8>),
}

pub(crate) fn write_frame(writer: &mut impl Write, frame: &Frame) -> io::Result<()> {
    let (tag, body) = match frame {
        Frame::Message(message) => (TAG_MESSAGE, serde_json::to_vec(message)?),
        Frame::Output(term, bytes) | Frame::Input(term, bytes) => {
            let mut body = Vec::with_capacity(8 + bytes.len());
            body.extend_from_slice(&term.to_le_bytes());
            body.extend_from_slice(bytes);
            let tag = if matches!(frame, Frame::Output(..)) {
                TAG_OUTPUT
            } else {
                TAG_INPUT
            };
            (tag, body)
        }
    };
    if body.len() + 1 > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "frame too large",
        ));
    }
    let mut head = [0u8; 5];
    head[..4].copy_from_slice(&((body.len() + 1) as u32).to_le_bytes());
    head[4] = tag;
    writer.write_all(&head)?;
    writer.write_all(&body)?;
    writer.flush()
}

/// Reads one frame; `None` at a clean end of stream.
pub(crate) fn read_frame(reader: &mut impl Read) -> io::Result<Option<Frame>> {
    let mut length = [0u8; 4];
    match reader.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "bad frame length",
        ));
    }
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    let tag = body[0];
    let payload = &body[1..];
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "bad frame");
    Ok(Some(match tag {
        TAG_MESSAGE => Frame::Message(serde_json::from_slice(payload).map_err(|_| invalid())?),
        TAG_OUTPUT | TAG_INPUT => {
            let term =
                u64::from_le_bytes(payload.get(..8).ok_or_else(invalid)?.try_into().unwrap());
            let bytes = payload[8..].to_vec();
            if tag == TAG_OUTPUT {
                Frame::Output(term, bytes)
            } else {
                Frame::Input(term, bytes)
            }
        }
        _ => return Err(invalid()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let frames = [
            Frame::Message(Message::Hello {
                version: VERSION,
                keep: true,
                origin: Some("a".into()),
            }),
            Frame::Output(7, b"\x1b[1mhi".to_vec()),
            Frame::Input(u64::MAX, Vec::new()),
            Frame::Message(Message::Info {
                term: 3,
                foreground: Some(42),
                cwd: Some("/tmp".into()),
                command: None,
            }),
        ];
        let mut bytes = Vec::new();
        for frame in &frames {
            write_frame(&mut bytes, frame).unwrap();
        }
        let mut reader = bytes.as_slice();
        for frame in frames {
            assert_eq!(read_frame(&mut reader).unwrap(), Some(frame));
        }
        assert_eq!(read_frame(&mut reader).unwrap(), None);
    }

    #[test]
    fn rejects_oversized_frames() {
        let mut reader: &[u8] = &[0xff, 0xff, 0xff, 0x7f, 1];
        assert!(read_frame(&mut reader).is_err());
    }
}
