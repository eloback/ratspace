//! The compositor's side of the host: one connection to the local daemon,
//! shared by every hosted terminal.
use std::{
    collections::HashMap,
    io,
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};

use super::protocol::{Frame, Message, TermSummary, VERSION, read_frame, write_frame};

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) enum Event {
    Data(Vec<u8>),
    /// The program exited, another client took the terminal, or the
    /// daemon went away.
    Closed(Option<u32>),
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)] // cwd and command are for terminals on other machines.
pub(crate) struct TermInfo {
    pub foreground: Option<u32>,
    pub cwd: Option<String>,
    pub command: Option<String>,
}

struct Sink {
    events: Sender<Event>,
    info: Arc<Mutex<TermInfo>>,
}

/// A request waiting for its answer, and the terminal it registers.
type Pending = (SyncSender<Message>, Option<Sink>);

pub(crate) struct Connection {
    frames: SyncSender<Frame>,
    alive: AtomicBool,
    next_req: AtomicU64,
    replies: Mutex<HashMap<u64, Pending>>,
    sinks: Mutex<HashMap<u64, Sink>>,
    #[allow(dead_code)]
    pub host: String,
}

static CONNECTION: OnceLock<Mutex<Option<Arc<Connection>>>> = OnceLock::new();

/// The connection to the local daemon, opened (and the daemon started) on
/// first use, and again after the daemon went away.
pub(crate) fn connection() -> Result<Arc<Connection>> {
    let slot = CONNECTION.get_or_init(Default::default);
    let mut slot = slot.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(connection) = slot.as_ref().filter(|c| c.alive.load(Ordering::Acquire)) {
        return Ok(connection.clone());
    }
    let connection = Connection::open(super::connect_or_start()?)?;
    *slot = Some(connection.clone());
    Ok(connection)
}

impl Connection {
    pub(crate) fn open(stream: UnixStream) -> Result<Arc<Self>> {
        let mut reader = stream.try_clone()?;
        let mut writer = io::BufWriter::new(stream);
        write_frame(
            &mut writer,
            &Frame::Message(Message::Hello { version: VERSION }),
        )?;
        reader.set_read_timeout(Some(REPLY_TIMEOUT))?;
        let host = match read_frame(&mut reader)? {
            Some(Frame::Message(Message::Welcome { version, host })) if version == VERSION => host,
            Some(Frame::Message(Message::Welcome { version, .. })) => {
                bail!(
                    "the host daemon speaks protocol {version}, not {VERSION}; restart it with 'ratspace host stop'"
                )
            }
            _ => bail!("the host daemon didn't answer"),
        };
        reader.set_read_timeout(None)?;
        let (frames, queue) = mpsc::sync_channel::<Frame>(4096);
        let connection = Arc::new(Self {
            frames,
            alive: AtomicBool::new(true),
            next_req: AtomicU64::new(1),
            replies: Mutex::default(),
            sinks: Mutex::default(),
            host,
        });
        thread::Builder::new()
            .name("ratspace-host-send".into())
            .spawn(move || {
                for frame in queue {
                    if write_frame(&mut writer, &frame).is_err() {
                        break;
                    }
                }
            })?;
        let weak = Arc::downgrade(&connection);
        thread::Builder::new()
            .name("ratspace-host-receive".into())
            .spawn(move || {
                while let Ok(Some(frame)) = read_frame(&mut reader) {
                    let Some(connection) = weak.upgrade() else {
                        return;
                    };
                    connection.dispatch(frame);
                }
                if let Some(connection) = weak.upgrade() {
                    connection.alive.store(false, Ordering::Release);
                    connection.replies.lock().unwrap().clear();
                    for (_, sink) in connection.sinks.lock().unwrap().drain() {
                        let _ = sink.events.send(Event::Closed(None));
                    }
                }
            })?;
        Ok(connection)
    }

    fn dispatch(&self, frame: Frame) {
        let sinks = || self.sinks.lock().unwrap_or_else(|p| p.into_inner());
        match frame {
            Frame::Output(term, bytes) => {
                if let Some(sink) = sinks().get(&term) {
                    let _ = sink.events.send(Event::Data(bytes));
                }
            }
            Frame::Input(..) => {}
            Frame::Message(message) => match message {
                Message::Ready { req, term, .. } => {
                    // Register the terminal before reading its first output.
                    if let Some((reply, sink)) = self.replies.lock().unwrap().remove(&req) {
                        if let Some(sink) = sink {
                            sinks().insert(term, sink);
                        }
                        let _ = reply.send(message);
                    }
                }
                Message::Failed { req, .. } | Message::Terms { req, .. } => {
                    if let Some((reply, _)) = self.replies.lock().unwrap().remove(&req) {
                        let _ = reply.send(message);
                    }
                }
                Message::Exited { term, code } => {
                    if let Some(sink) = sinks().remove(&term) {
                        let _ = sink.events.send(Event::Closed(code));
                    }
                }
                Message::Detached { term } => {
                    if let Some(sink) = sinks().remove(&term) {
                        let _ = sink.events.send(Event::Closed(None));
                    }
                }
                Message::Info {
                    term,
                    foreground,
                    cwd,
                    command,
                } => {
                    if let Some(sink) = sinks().get(&term) {
                        *sink.info.lock().unwrap() = TermInfo {
                            foreground,
                            cwd,
                            command,
                        };
                    }
                }
                _ => {}
            },
        }
    }

    fn send(&self, frame: Frame) -> bool {
        self.alive.load(Ordering::Acquire) && self.frames.try_send(frame).is_ok()
    }

    fn request(&self, build: impl FnOnce(u64) -> Message, sink: Option<Sink>) -> Result<Message> {
        let req = self.next_req.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::sync_channel(1);
        self.replies.lock().unwrap().insert(req, (tx, sink));
        if !self.send(Frame::Message(build(req))) {
            self.replies.lock().unwrap().remove(&req);
            bail!("the host daemon is unavailable");
        }
        match rx.recv_timeout(REPLY_TIMEOUT) {
            Ok(message) => Ok(message),
            Err(RecvTimeoutError::Timeout) => {
                self.replies.lock().unwrap().remove(&req);
                bail!("the host daemon didn't answer")
            }
            Err(RecvTimeoutError::Disconnected) => bail!("the host daemon went away"),
        }
    }

    pub(crate) fn list(&self) -> Result<Vec<TermSummary>> {
        match self.request(|req| Message::List { req }, None)? {
            Message::Terms { terms, .. } => Ok(terms),
            _ => Err(anyhow!("unexpected answer")),
        }
    }

    fn open_term(self: &Arc<Self>, message: impl FnOnce(u64) -> Message) -> Result<HostedPty> {
        let (events, output) = mpsc::channel();
        let info = Arc::new(Mutex::new(TermInfo::default()));
        let sink = Sink {
            events,
            info: info.clone(),
        };
        match self.request(message, Some(sink))? {
            Message::Ready { term, pid, .. } => Ok(HostedPty {
                connection: self.clone(),
                term,
                pid,
                output,
                info,
                closed: false,
                code: None,
            }),
            Message::Failed { message, .. } => Err(anyhow!(message)),
            _ => Err(anyhow!("unexpected answer")),
        }
    }
}

/// A terminal the daemon runs, as a pane sees it.
pub(crate) struct HostedPty {
    connection: Arc<Connection>,
    term: u64,
    pid: Option<u32>,
    output: Receiver<Event>,
    info: Arc<Mutex<TermInfo>>,
    closed: bool,
    code: Option<u32>,
}

impl HostedPty {
    pub(crate) fn create(
        argv: Vec<String>,
        cwd: String,
        env: HashMap<String, String>,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        let connection = connection()?;
        connection
            .open_term(|req| Message::Create {
                req,
                argv,
                cwd,
                env,
                cols,
                rows,
            })
            .context("start a terminal on the host")
    }

    pub(crate) fn attach(term: u64, cols: u16, rows: u16) -> Result<Self> {
        let connection = connection()?;
        connection.open_term(|req| Message::Attach {
            req,
            term,
            cols,
            rows,
        })
    }

    pub(crate) fn term(&self) -> u64 {
        self.term
    }

    pub(crate) fn process_id(&self) -> Option<u32> {
        self.pid
    }

    pub(crate) fn foreground_pid(&self) -> Option<u32> {
        self.info.lock().unwrap().foreground
    }

    #[allow(dead_code)]
    pub(crate) fn info(&self) -> TermInfo {
        self.info.lock().unwrap().clone()
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(256 * 1024) {
            self.connection
                .send(Frame::Input(self.term, chunk.to_vec()));
        }
    }

    pub(crate) fn resize(&self, cols: u16, rows: u16) {
        self.connection.send(Frame::Message(Message::Resize {
            term: self.term,
            cols: cols.max(1),
            rows: rows.max(1),
        }));
    }

    /// The next output chunk; `Err(code)` once the terminal closed.
    pub(crate) fn poll(&mut self) -> Result<Option<Vec<u8>>, ()> {
        if self.closed {
            return Err(());
        }
        match self.output.try_recv() {
            Ok(Event::Data(bytes)) => Ok(Some(bytes)),
            Ok(Event::Closed(code)) => {
                self.closed = true;
                self.code = code;
                Err(())
            }
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => {
                self.closed = true;
                Err(())
            }
        }
    }

    pub(crate) fn exit_code(&self) -> u32 {
        self.code.unwrap_or(0)
    }

    /// Hangs up the terminal's program. It stays attached, so the daemon
    /// forgets it once it exits.
    pub(crate) fn kill(mut self) {
        self.connection
            .send(Frame::Message(Message::Kill { term: self.term }));
        self.closed = true;
    }
}

impl Drop for HostedPty {
    /// A pane dropped without being closed leaves its program running.
    fn drop(&mut self) {
        if !self.closed {
            self.connection
                .send(Frame::Message(Message::Detach { term: self.term }));
        }
        self.connection.sinks.lock().unwrap().remove(&self.term);
    }
}
