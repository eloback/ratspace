//! The compositor's side of the host: connections to host daemons, the
//! local one over its socket and remote ones over
//! `ssh machine ratspace host bridge`, shared by their terminals.
use std::{
    collections::HashMap,
    io::{BufWriter, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};

use super::protocol::{Frame, Message, TermSummary, VERSION, read_frame, write_frame};
use crate::config::MachineConfig;

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a machine whose daemon couldn't be reached is not tried again
/// for new terminals, which then fall back to plain SSH.
const FAILURE_MEMORY: Duration = Duration::from_secs(60);

pub(crate) enum Event {
    Data(Vec<u8>),
    /// The program exited, or another client took the terminal.
    Closed(Option<u32>),
    /// The connection to the daemon went away; the terminal may still run.
    Lost,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TermInfo {
    pub foreground: Option<u32>,
    pub cwd: Option<String>,
    pub command: Option<String>,
}

struct Sink {
    events: SyncSender<Event>,
    info: Arc<Mutex<TermInfo>>,
}

/// Output chunks queued for a pane before its connection waits for it.
const SINK_QUEUE: usize = 256;

/// A request waiting for its answer, and the terminal it registers.
type Pending = (SyncSender<Message>, Option<Sink>);

pub(crate) struct Connection {
    frames: SyncSender<Frame>,
    alive: AtomicBool,
    next_req: AtomicU64,
    replies: Mutex<HashMap<u64, Pending>>,
    sinks: Mutex<HashMap<u64, Sink>>,
    /// The daemon's home directory, for titles of remote terminals.
    pub home: Option<String>,
    /// The daemon's run, which its terminal IDs belong to.
    pub instance: Option<String>,
    /// Requests that timed out, and whether each created a terminal.
    abandoned: Mutex<HashMap<u64, bool>>,
    /// The ssh process of a remote connection.
    child: Mutex<Option<Child>>,
}

#[derive(Default)]
struct Registry {
    connections: HashMap<Option<String>, Arc<Connection>>,
    failures: HashMap<String, Instant>,
}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> std::sync::MutexGuard<'static, Registry> {
    REGISTRY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

/// The connection to a machine's daemon (the local one for `None`),
/// opened, and the daemon started, on first use and after it went away.
pub(crate) fn connection(machine: Option<&MachineConfig>) -> Result<Arc<Connection>> {
    let key = machine.map(|m| m.name.clone());
    if let Some(connection) = registry()
        .connections
        .get(&key)
        .filter(|c| c.alive.load(Ordering::Acquire))
    {
        return Ok(connection.clone());
    }
    // Connect without holding the registry: ssh can take seconds.
    let connection = match machine {
        None => {
            let stream = super::connect_or_start()?;
            let reader = stream.try_clone()?;
            Connection::open(Box::new(reader), Box::new(stream), None, super::keep())?
        }
        Some(machine) => connect_remote(machine)?,
    };
    let mut registry = registry();
    if let Some(name) = &key {
        registry.failures.remove(name);
    }
    registry.connections.insert(key, connection.clone());
    Ok(connection)
}

/// Whether new terminals on `machine` should try its daemon.
pub(crate) fn worth_trying(machine: &MachineConfig) -> bool {
    registry()
        .failures
        .get(&machine.name)
        .is_none_or(|at| at.elapsed() >= FAILURE_MEMORY)
}

fn note_failure(machine: &MachineConfig) {
    registry()
        .failures
        .insert(machine.name.clone(), Instant::now());
}

fn connect_remote(machine: &MachineConfig) -> Result<Arc<Connection>> {
    let mut command = Command::new("ssh");
    command
        .args(&machine.ssh_args)
        // Never prompt: a terminal that needs a password or a new host key
        // falls back to plain ssh, where the user can answer.
        .args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=5"])
        .arg(machine.destination())
        .arg("--")
        .arg(format!("{} host bridge", machine.remote_command()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().context("start ssh")?;
    let reader = child.stdout.take().context("ssh stdout")?;
    let writer = child.stdin.take().context("ssh stdin")?;
    // Terminals on other machines survive a lost connection.
    match Connection::open(Box::new(reader), Box::new(writer), Some(child), true) {
        Ok(connection) => Ok(connection),
        Err(error) => {
            note_failure(machine);
            Err(error).with_context(|| format!("reach the host daemon on {}", machine.name))
        }
    }
}

impl Connection {
    pub(crate) fn open(
        mut reader: Box<dyn Read + Send>,
        writer: Box<dyn Write + Send>,
        child: Option<Child>,
        keep: bool,
    ) -> Result<Arc<Self>> {
        let mut writer = BufWriter::new(writer);
        write_frame(
            &mut writer,
            &Frame::Message(Message::Hello {
                version: VERSION,
                keep,
            }),
        )?;
        // A pipe has no read timeout: wait for the answer on a thread.
        let (answer, answered) = mpsc::channel();
        thread::spawn(move || {
            let frame = read_frame(&mut reader);
            let _ = answer.send((frame, reader));
        });
        let (frame, mut reader) = match answered.recv_timeout(REPLY_TIMEOUT + REPLY_TIMEOUT) {
            Ok(answer) => answer,
            Err(_) => {
                if let Some(mut child) = child {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                bail!("the host daemon didn't answer")
            }
        };
        let (home, instance) = match frame {
            Ok(Some(Frame::Message(Message::Welcome {
                version,
                home,
                instance,
                ..
            }))) if version == VERSION => (home, instance),
            Ok(Some(Frame::Message(Message::Welcome { version, .. }))) => {
                bail!(
                    "the host daemon speaks protocol {version}, not {VERSION}; restart it with 'ratspace host stop'"
                )
            }
            _ => bail!("the host daemon didn't answer"),
        };
        let (frames, queue) = mpsc::sync_channel::<Frame>(4096);
        let connection = Arc::new(Self {
            frames,
            alive: AtomicBool::new(true),
            next_req: AtomicU64::new(1),
            replies: Mutex::default(),
            sinks: Mutex::default(),
            home,
            instance,
            abandoned: Mutex::default(),
            child: Mutex::new(child),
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
                    connection.lost();
                }
            })?;
        Ok(connection)
    }

    fn lost(&self) {
        self.alive.store(false, Ordering::Release);
        self.replies.lock().unwrap().clear();
        let sinks: Vec<_> = self.sinks.lock().unwrap().drain().collect();
        for (_, sink) in sinks {
            let _ = sink.events.send(Event::Lost);
        }
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn dispatch(&self, frame: Frame) {
        let sinks = || self.sinks.lock().unwrap_or_else(|p| p.into_inner());
        match frame {
            Frame::Output(term, bytes) => {
                // Wait for a busy pane without holding the table.
                let events = sinks().get(&term).map(|sink| sink.events.clone());
                if let Some(events) = events {
                    let _ = events.send(Event::Data(bytes));
                }
            }
            Frame::Input(..) => {}
            Frame::Message(message) => match message {
                Message::Ready { req, term, .. } => {
                    // Register the terminal before reading its first output.
                    let pending = self.replies.lock().unwrap().remove(&req);
                    if let Some((reply, sink)) = pending {
                        if let Some(sink) = sink {
                            sinks().insert(term, sink);
                        }
                        let _ = reply.send(message);
                    } else if let Some(created) = self.abandoned.lock().unwrap().remove(&req) {
                        // Nobody waits for it any more: don't leave it behind.
                        let _ = self.frames.try_send(Frame::Message(if created {
                            Message::Kill { term }
                        } else {
                            Message::Detach { term }
                        }));
                    }
                }
                Message::Failed { req, .. } | Message::Terms { req, .. } => {
                    if let Some((reply, _)) = self.replies.lock().unwrap().remove(&req) {
                        let _ = reply.send(message);
                    }
                }
                Message::Exited { term, code } => {
                    let sink = sinks().remove(&term);
                    if let Some(sink) = sink {
                        let _ = sink.events.send(Event::Closed(code));
                    }
                }
                Message::Detached { term } => {
                    let sink = sinks().remove(&term);
                    if let Some(sink) = sink {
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
        let message = build(req);
        let creates = matches!(message, Message::Create { .. });
        if !self.send(Frame::Message(message)) {
            self.replies.lock().unwrap().remove(&req);
            bail!("the host daemon is unavailable");
        }
        match rx.recv_timeout(REPLY_TIMEOUT) {
            Ok(message) => Ok(message),
            Err(RecvTimeoutError::Timeout) => {
                if self.replies.lock().unwrap().remove(&req).is_some() {
                    self.abandoned.lock().unwrap().insert(req, creates);
                }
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

    fn open_term(self: &Arc<Self>, message: impl FnOnce(u64) -> Message) -> Result<Live> {
        let (events, output) = mpsc::sync_channel(SINK_QUEUE);
        let info = Arc::new(Mutex::new(TermInfo::default()));
        let sink = Sink {
            events,
            info: info.clone(),
        };
        match self.request(message, Some(sink))? {
            Message::Ready { term, pid, .. } => Ok(Live {
                connection: self.clone(),
                term,
                pid,
                output,
                info,
            }),
            Message::Failed { message, .. } => Err(anyhow!(message)),
            _ => Err(anyhow!("unexpected answer")),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.get_mut().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// An attached terminal on one connection.
struct Live {
    connection: Arc<Connection>,
    term: u64,
    pid: Option<u32>,
    output: Receiver<Event>,
    info: Arc<Mutex<TermInfo>>,
}

/// What to start when there is no terminal to attach to.
#[derive(Clone)]
struct Create {
    argv: Vec<String>,
    cwd: String,
    env: HashMap<String, String>,
}

enum Link {
    Live(Live),
    /// Connecting in the background: at first, after the connection went
    /// away, or while the machine is unreachable.
    Waiting {
        retry_at: Instant,
        delay: Duration,
        attempt: Option<Receiver<Result<Live>>>,
        told: bool,
    },
    Closed,
}

/// What polling a hosted terminal found.
pub(crate) enum HostedPoll {
    Data(Vec<u8>),
    Empty,
    Closed,
    /// The first connection failed: the caller may start the terminal
    /// another way.
    Unreachable(anyhow::Error),
}

/// A terminal a host daemon runs, as a pane sees it.
pub(crate) struct HostedPty {
    machine: Option<MachineConfig>,
    term: Option<u64>,
    pid: Option<u32>,
    size: (u16, u16),
    link: Link,
    create: Option<Create>,
    /// Whether it was ever attached; until then a failure is reported, not retried.
    attached: bool,
    /// Input typed before the terminal was attached.
    pending: Vec<u8>,
    code: Option<u32>,
    info: TermInfo,
    home: Option<String>,
    /// The daemon run `term` belongs to.
    instance: Option<String>,
}

fn waiting() -> Link {
    Link::Waiting {
        retry_at: Instant::now(),
        delay: Duration::from_secs(1),
        attempt: None,
        told: false,
    }
}

/// Whether an attach failed because the terminal is gone, not the daemon.
fn gone(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    text.contains("no such terminal") || text.contains("program exited")
}

impl HostedPty {
    /// Starts a terminal on the local daemon.
    pub(crate) fn create_local(
        argv: Vec<String>,
        cwd: String,
        env: HashMap<String, String>,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        let create = Create { argv, cwd, env };
        let live = open(None, None, None, Some(&create), (cols, rows))
            .context("start a terminal on the host")?;
        Ok(Self::live(None, live, (cols, rows)))
    }

    /// Attaches to a terminal of the local daemon, of its run `instance`.
    pub(crate) fn attach_local(
        term: u64,
        instance: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        let live = open(None, Some(term), instance, None, (cols, rows))?;
        Ok(Self::live(None, live, (cols, rows)))
    }

    /// A terminal on another machine, connected in the background: attached
    /// to `term` if given (and still there), else started.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn remote(
        machine: &MachineConfig,
        term: Option<u64>,
        instance: Option<String>,
        argv: Vec<String>,
        cwd: String,
        env: HashMap<String, String>,
        cols: u16,
        rows: u16,
    ) -> Self {
        Self {
            machine: Some(machine.clone()),
            term,
            pid: None,
            size: (cols.max(1), rows.max(1)),
            link: waiting(),
            create: Some(Create { argv, cwd, env }),
            // A restored terminal waits for its machine instead of falling back.
            attached: term.is_some(),
            pending: Vec::new(),
            code: None,
            info: TermInfo::default(),
            home: None,
            instance,
        }
    }

    fn live(machine: Option<&MachineConfig>, live: Live, size: (u16, u16)) -> Self {
        Self {
            machine: machine.cloned(),
            term: Some(live.term),
            pid: live.pid,
            size,
            home: live.connection.home.clone(),
            instance: live.connection.instance.clone(),
            link: Link::Live(live),
            create: None,
            attached: true,
            pending: Vec::new(),
            code: None,
            info: TermInfo::default(),
        }
    }

    pub(crate) fn size(&self) -> (u16, u16) {
        self.size
    }

    /// The daemon run the terminal belongs to.
    pub(crate) fn instance(&self) -> Option<&str> {
        self.instance.as_deref()
    }

    /// The daemon's terminal, once known.
    pub(crate) fn term(&self) -> Option<u64> {
        self.term
    }

    /// The machine the terminal runs on; `None` is this one.
    pub(crate) fn machine(&self) -> Option<&str> {
        self.machine.as_ref().map(|m| m.name.as_str())
    }

    /// The program's process ID, on this machine only.
    pub(crate) fn process_id(&self) -> Option<u32> {
        self.pid.filter(|_| self.machine.is_none())
    }

    pub(crate) fn foreground_pid(&self) -> Option<u32> {
        self.info.foreground.filter(|_| self.machine.is_none())
    }

    /// What runs in the terminal, as its daemon last reported it.
    pub(crate) fn info(&self) -> &TermInfo {
        &self.info
    }

    /// The daemon's home directory.
    pub(crate) fn home(&self) -> Option<&str> {
        self.home.as_deref()
    }

    pub(crate) fn write(&mut self, bytes: &[u8]) {
        match &self.link {
            Link::Live(live) => {
                for chunk in bytes.chunks(256 * 1024) {
                    live.connection
                        .send(Frame::Input(live.term, chunk.to_vec()));
                }
            }
            // Keep what is typed while connecting, within reason.
            Link::Waiting { .. }
                if !self.attached && self.pending.len() + bytes.len() <= 64 * 1024 =>
            {
                self.pending.extend_from_slice(bytes);
            }
            _ => {}
        }
    }

    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        self.size = (cols.max(1), rows.max(1));
        if let Link::Live(live) = &self.link {
            live.connection.send(Frame::Message(Message::Resize {
                term: live.term,
                cols: self.size.0,
                rows: self.size.1,
            }));
        }
    }

    fn name(&self) -> &str {
        self.machine
            .as_ref()
            .map_or("the host daemon", |m| m.name.as_str())
    }

    pub(crate) fn poll(&mut self) -> HostedPoll {
        match &mut self.link {
            Link::Closed => HostedPoll::Closed,
            Link::Live(live) => {
                self.info = live.info.lock().unwrap().clone();
                match live.output.try_recv() {
                    Ok(Event::Data(bytes)) => HostedPoll::Data(bytes),
                    Ok(Event::Closed(code)) => {
                        self.code = code;
                        self.link = Link::Closed;
                        HostedPoll::Closed
                    }
                    Err(TryRecvError::Empty) => HostedPoll::Empty,
                    Ok(Event::Lost) | Err(TryRecvError::Disconnected) => {
                        let notice = format!(
                            "\r\n\x1b[0;2m[ratspace] lost the connection to {}; reconnecting…\x1b[0m\r\n",
                            self.name()
                        );
                        self.link = waiting();
                        if let Link::Waiting { told, .. } = &mut self.link {
                            *told = true;
                        }
                        HostedPoll::Data(notice.into_bytes())
                    }
                }
            }
            Link::Waiting {
                retry_at,
                delay,
                attempt,
                told,
            } => {
                if let Some(pending) = attempt {
                    match pending.try_recv() {
                        Ok(Ok(live)) => {
                            self.term = Some(live.term);
                            self.pid = live.pid;
                            self.home = live.connection.home.clone();
                            self.instance = live.connection.instance.clone();
                            self.attached = true;
                            if !self.pending.is_empty() {
                                live.connection.send(Frame::Input(
                                    live.term,
                                    std::mem::take(&mut self.pending),
                                ));
                            }
                            live.connection.send(Frame::Message(Message::Resize {
                                term: live.term,
                                cols: self.size.0,
                                rows: self.size.1,
                            }));
                            self.link = Link::Live(live);
                            return HostedPoll::Empty;
                        }
                        Ok(Err(error)) if gone(&error) && self.create.is_none() => {
                            self.link = Link::Closed;
                            return HostedPoll::Closed;
                        }
                        Ok(Err(error)) if !self.attached => {
                            self.link = Link::Closed;
                            return HostedPoll::Unreachable(error);
                        }
                        Ok(Err(error)) => {
                            *attempt = None;
                            *retry_at = Instant::now() + *delay;
                            *delay = (*delay * 2).min(Duration::from_secs(30));
                            if !*told {
                                *told = true;
                                let notice = format!(
                                    "\r\n\x1b[0;2m[ratspace] can't reach {}: {error:#}; retrying…\x1b[0m\r\n",
                                    self.machine
                                        .as_ref()
                                        .map_or("the host daemon", |m| m.name.as_str())
                                );
                                return HostedPoll::Data(notice.into_bytes());
                            }
                        }
                        Err(TryRecvError::Empty) => {}
                        Err(TryRecvError::Disconnected) => *attempt = None,
                    }
                    return HostedPoll::Empty;
                }
                if Instant::now() >= *retry_at {
                    let (tx, rx) = mpsc::channel();
                    let machine = self.machine.clone();
                    let (term, size, create) = (self.term, self.size, self.create.clone());
                    let instance = self.instance.clone();
                    thread::spawn(move || {
                        let result = open(
                            machine.as_ref(),
                            term,
                            instance.as_deref(),
                            create.as_ref(),
                            size,
                        );
                        let _ = tx.send(result);
                    });
                    *attempt = Some(rx);
                }
                HostedPoll::Empty
            }
        }
    }

    pub(crate) fn exit_code(&self) -> u32 {
        self.code.unwrap_or(0)
    }

    /// Hangs up the terminal's program. It stays attached, so the daemon
    /// forgets it once it exits.
    pub(crate) fn kill(mut self) {
        if let Link::Live(live) = &self.link {
            live.connection
                .send(Frame::Message(Message::Kill { term: live.term }));
        }
        self.link = Link::Closed;
    }
}

/// Attaches to `term`, or, without one or once it is gone, starts `create`.
/// A terminal of another daemon run than `instance` is gone too.
fn open(
    machine: Option<&MachineConfig>,
    term: Option<u64>,
    instance: Option<&str>,
    create: Option<&Create>,
    (cols, rows): (u16, u16),
) -> Result<Live> {
    let connection = connection(machine)?;
    let term = term.filter(|_| {
        instance.is_none_or(|instance| connection.instance.as_deref() == Some(instance))
    });
    if let Some(term) = term {
        match connection.open_term(|req| Message::Attach {
            req,
            term,
            cols,
            rows,
        }) {
            Ok(live) => return Ok(live),
            Err(error) if gone(&error) && create.is_some() => {}
            Err(error) => return Err(error),
        }
    }
    let create = create.context("no such terminal")?.clone();
    connection.open_term(|req| Message::Create {
        req,
        argv: create.argv,
        cwd: create.cwd,
        env: create.env,
        cols,
        rows,
    })
}

impl Drop for HostedPty {
    /// A pane dropped without being closed leaves its program running.
    fn drop(&mut self) {
        if let Link::Live(live) = &self.link {
            live.connection
                .send(Frame::Message(Message::Detach { term: live.term }));
            live.connection.sinks.lock().unwrap().remove(&live.term);
        }
    }
}
