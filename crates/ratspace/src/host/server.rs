//! The host daemon: owns terminals so they outlive the compositor. One runs
//! per user and machine, started on demand, and exits once it has no
//! terminals and no clients.
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, DirBuilder, File, Permissions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        mpsc::{self, Sender, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use smithay::reexports::rustix::fs::{FlockOperation, flock};

use super::protocol::{Frame, Message, TermSummary, VERSION, read_frame, write_frame};
use crate::terminal::Terminal;

const IDLE_EXIT: Duration = Duration::from_secs(30);
const INPUT_QUEUE: usize = 1024;
/// Output of a terminal sent but not yet acknowledged, before the terminal
/// stops being read.
const WINDOW: usize = 1 << 20;
/// How long a killed terminal's programs get to exit after the hangup.
const KILL_GRACE: Duration = Duration::from_secs(3);
const MAX_COLS: u16 = 1000;
const MAX_ROWS: u16 = 500;

struct Term {
    master: Box<dyn MasterPty + Send>,
    input: SyncSender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    pid: Option<u32>,
    terminal: Terminal,
    owner: Option<u64>,
    /// The origin of the client that created it.
    origin: Option<String>,
    credit: Arc<Credit>,
    info: (Option<u32>, Option<String>, Option<String>),
}

/// A terminal's output in flight to its client. The terminal is read only
/// while the window has room, which makes its program wait, as a local PTY
/// would. Each owner gets a generation of its own: a new owner, a detach or
/// a kill wakes the reader, and output meant for the old owner is dropped
/// (a new owner's repaint has it already).
#[derive(Default)]
struct Credit {
    /// Unacknowledged bytes, and the generation.
    state: Mutex<(usize, u64)>,
    changed: Condvar,
}

impl Credit {
    fn state(&self) -> MutexGuard<'_, (usize, u64)> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn generation(&self) -> u64 {
        self.state().1
    }

    /// Waits for room for `bytes`; false once the generation changed.
    fn reserve(&self, generation: u64, bytes: usize) -> bool {
        let mut state = self.state();
        loop {
            if state.1 != generation {
                return false;
            }
            if state.0 < WINDOW {
                state.0 += bytes;
                return true;
            }
            state = self
                .changed
                .wait_timeout(state, Duration::from_secs(1))
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    fn ack(&self, bytes: u64) {
        let mut state = self.state();
        state.0 = state
            .0
            .saturating_sub(usize::try_from(bytes).unwrap_or(usize::MAX));
        self.changed.notify_all();
    }

    /// Starts a new generation with an empty window.
    fn reset(&self) {
        let mut state = self.state();
        state.0 = 0;
        state.1 += 1;
        self.changed.notify_all();
    }
}

struct Client {
    frames: Sender<Frame>,
    stream: UnixStream,
    /// Whether its terminals outlive it.
    keep: bool,
    origin: Option<String>,
}

#[derive(Default)]
struct Daemon {
    terms: BTreeMap<u64, Term>,
    next_term: u64,
    clients: HashMap<u64, Client>,
    next_client: u64,
    idle_since: Option<Instant>,
    /// Tells this run's terminal IDs from another run's.
    instance: String,
}

type Shared = Arc<Mutex<Daemon>>;

fn lock(shared: &Shared) -> MutexGuard<'_, Daemon> {
    shared.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl Daemon {
    /// Queues a message for a client; output goes through `relay`.
    fn send(&mut self, client: u64, frame: Frame) {
        let Some(target) = self.clients.get(&client) else {
            return;
        };
        if target.frames.send(frame).is_err() {
            self.drop_client(client);
        }
    }

    /// Forgets a client and hangs up on it, so it reconnects if it can.
    fn drop_client(&mut self, client: u64) {
        let keep = match self.clients.remove(&client) {
            Some(gone) => {
                let _ = gone.stream.shutdown(std::net::Shutdown::Both);
                gone.keep
            }
            None => true,
        };
        let owned: Vec<u64> = self
            .terms
            .iter()
            .filter(|(_, term)| term.owner == Some(client))
            .map(|(&id, _)| id)
            .collect();
        for id in owned {
            if keep {
                if let Some(term) = self.terms.get_mut(&id) {
                    term.owner = None;
                    term.credit.reset();
                }
            } else if let Some(term) = self.terms.remove(&id) {
                kill(term);
            }
        }
    }
}

/// The directory of the daemon's socket and lock.
pub(crate) fn directory() -> PathBuf {
    crate::api::runtime_dir().join("ratspace-host")
}

pub(crate) fn socket_path() -> PathBuf {
    directory().join("host.sock")
}

/// Runs the daemon until it is idle. Returns at once if one already runs.
pub(crate) fn serve() -> Result<()> {
    let directory = directory();
    match DirBuilder::new().mode(0o700).create(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error).context("create the host directory"),
    }
    fs::set_permissions(&directory, Permissions::from_mode(0o700))?;
    let lock_file = File::create(directory.join("host.lock")).context("open the host lock")?;
    if flock(&lock_file, FlockOperation::NonBlockingLockExclusive).is_err() {
        return Ok(());
    }
    fs::write(directory.join("host.pid"), std::process::id().to_string())?;
    let path = socket_path();
    let _ = fs::remove_file(&path);
    let listener = UnixListener::bind(&path).context("bind the host socket")?;
    fs::set_permissions(&path, Permissions::from_mode(0o600))?;
    let shared: Shared = Arc::default();
    {
        let mut daemon = lock(&shared);
        daemon.idle_since = Some(Instant::now());
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        daemon.instance = format!("{}-{started:x}", std::process::id());
    }
    {
        let shared = shared.clone();
        let path = path.clone();
        thread::Builder::new()
            .name("ratspace-host-info".into())
            .spawn(move || watch(shared, &path, lock_file))?;
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let shared = shared.clone();
        let _ = thread::Builder::new()
            .name("ratspace-host-client".into())
            .spawn(move || {
                if let Err(error) = serve_client(&shared, stream) {
                    eprintln!("ratspace host: client: {error:#}");
                }
            });
    }
    Ok(())
}

/// Reports what runs in each attached terminal, and stops the daemon once
/// it has been idle for a while.
fn watch(shared: Shared, path: &Path, _lock: File) {
    loop {
        thread::sleep(Duration::from_millis(500));
        let mut daemon = lock(&shared);
        if daemon.terms.is_empty() && daemon.clients.is_empty() {
            let since = *daemon.idle_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= IDLE_EXIT {
                let _ = fs::remove_file(path);
                if let Some(directory) = path.parent() {
                    let _ = fs::remove_file(directory.join("host.pid"));
                }
                std::process::exit(0);
            }
        } else {
            daemon.idle_since = None;
        }
        let mut updates = Vec::new();
        for (&id, term) in &mut daemon.terms {
            let Some(owner) = term.owner else {
                continue;
            };
            let mut info = inspect(term);
            // An unreadable directory (a program of another user's, say)
            // keeps the last one known.
            if info.1.is_none() {
                info.1.clone_from(&term.info.1);
            }
            if info != term.info {
                term.info = info.clone();
                updates.push((owner, id, info));
            }
        }
        for (owner, term, (foreground, cwd, command)) in updates {
            daemon.send(
                owner,
                Frame::Message(Message::Info {
                    term,
                    foreground,
                    cwd,
                    command,
                }),
            );
        }
    }
}

fn inspect(term: &Term) -> (Option<u32>, Option<String>, Option<String>) {
    let foreground = term
        .master
        .process_group_leader()
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0);
    let pid = foreground.or(term.pid);
    let cwd = pid
        .and_then(|pid| fs::read_link(format!("/proc/{pid}/cwd")).ok())
        .map(|cwd| cwd.to_string_lossy().into_owned());
    let command = foreground
        .filter(|pid| Some(*pid) != term.pid)
        .and_then(|pid| fs::read_to_string(format!("/proc/{pid}/comm")).ok())
        .map(|comm| comm.trim().to_owned());
    (foreground, cwd, command)
}

fn serve_client(shared: &Shared, stream: UnixStream) -> Result<()> {
    let mut reader = stream.try_clone()?;
    let control = stream.try_clone()?;
    let mut writer = io::BufWriter::new(stream);
    let (frames, queue) = mpsc::channel::<Frame>();
    let id = {
        let mut daemon = lock(shared);
        daemon.next_client += 1;
        let id = daemon.next_client;
        daemon.clients.insert(
            id,
            Client {
                frames,
                stream: control,
                keep: true,
                origin: None,
            },
        );
        id
    };
    let writer_thread = thread::Builder::new()
        .name("ratspace-host-writer".into())
        .spawn(move || {
            for frame in queue {
                if write_frame(&mut writer, &frame).is_err() {
                    break;
                }
            }
        })?;
    let result = (|| -> Result<()> {
        while let Some(frame) = read_frame(&mut reader)? {
            handle(shared, id, frame)?;
        }
        Ok(())
    })();
    lock(shared).drop_client(id);
    let _ = writer_thread.join();
    result
}

fn handle(shared: &Shared, client: u64, frame: Frame) -> Result<()> {
    let mut daemon = lock(shared);
    match frame {
        Frame::Input(term, bytes) => {
            if let Some(term) = daemon.terms.get(&term).filter(|t| t.owner == Some(client)) {
                // Input past the queue's capacity is dropped, as a local
                // terminal drops input past its own.
                let _ = term.input.try_send(bytes);
            }
        }
        Frame::Output(..) => anyhow::bail!("clients don't send output"),
        Frame::Message(message) => match message {
            Message::Hello { keep, origin, .. } => {
                if let Some(target) = daemon.clients.get_mut(&client) {
                    target.keep = keep;
                    target.origin = origin.filter(|origin| !origin.is_empty());
                }
                let host = hostname();
                let instance = Some(daemon.instance.clone());
                daemon.send(
                    client,
                    Frame::Message(Message::Welcome {
                        version: VERSION,
                        host,
                        home: dirs::home_dir().map(|home| home.to_string_lossy().into_owned()),
                        instance,
                    }),
                );
            }
            Message::Create {
                req,
                argv,
                cwd,
                env,
                cols,
                rows,
            } => {
                let reply = match spawn(shared, &mut daemon, client, &argv, &cwd, &env, cols, rows)
                {
                    Ok((term, pid)) => Message::Ready { req, term, pid },
                    Err(error) => Message::Failed {
                        req,
                        message: format!("{error:#}"),
                    },
                };
                daemon.send(client, Frame::Message(reply));
            }
            Message::Attach {
                req,
                term,
                cols,
                rows,
            } => {
                let reply = attach(&mut daemon, client, term, cols, rows);
                match reply {
                    Ok((pid, repaint)) => {
                        daemon.send(client, Frame::Message(Message::Ready { req, term, pid }));
                        daemon.send(client, Frame::Output(term, repaint));
                    }
                    Err(message) => {
                        daemon.send(client, Frame::Message(Message::Failed { req, message }));
                    }
                }
            }
            Message::Resize { term, cols, rows } => {
                if let Some(term) = daemon
                    .terms
                    .get_mut(&term)
                    .filter(|t| t.owner == Some(client))
                {
                    resize(term, cols, rows);
                }
            }
            Message::Kill { term } => {
                // Its own terminal, or one nobody shows that a client of
                // its origin created.
                let origin = daemon.clients.get(&client).and_then(|c| c.origin.clone());
                if daemon.terms.get(&term).is_some_and(|t| match t.owner {
                    Some(owner) => owner == client,
                    None => origin.is_some() && t.origin == origin,
                }) && let Some(term) = daemon.terms.remove(&term)
                {
                    kill(term);
                }
            }
            Message::Detach { term } => {
                if let Some(term) = daemon
                    .terms
                    .get_mut(&term)
                    .filter(|t| t.owner == Some(client))
                {
                    term.owner = None;
                    term.credit.reset();
                }
            }
            Message::Ack { term, bytes } => {
                if let Some(term) = daemon.terms.get(&term).filter(|t| t.owner == Some(client)) {
                    term.credit.ack(bytes);
                }
            }
            Message::Launch {
                req,
                term,
                argv,
                cwd,
            } => {
                let owner = daemon.terms.get(&term).and_then(|t| t.owner);
                let reply = match owner {
                    Some(owner) => {
                        daemon.send(
                            owner,
                            Frame::Message(Message::Launch {
                                req: 0,
                                term,
                                argv,
                                cwd,
                            }),
                        );
                        Message::Done { req }
                    }
                    None => Message::Failed {
                        req,
                        message: "no Ratspace shows this terminal".into(),
                    },
                };
                daemon.send(client, Frame::Message(reply));
            }
            Message::Keep { keep } => {
                if let Some(target) = daemon.clients.get_mut(&client) {
                    target.keep = keep;
                }
            }
            Message::List { req } => {
                let origin = daemon.clients.get(&client).and_then(|c| c.origin.clone());
                let terms = daemon
                    .terms
                    .iter()
                    .map(|(&term, t)| TermSummary {
                        term,
                        pid: t.pid,
                        attached: t.owner.is_some(),
                        mine: origin.is_some() && t.origin == origin,
                        exited: false,
                        cwd: inspect(t).1,
                        command: inspect(t).2,
                    })
                    .collect();
                daemon.send(client, Frame::Message(Message::Terms { req, terms }));
            }
            _ => anyhow::bail!("unexpected message"),
        },
    }
    Ok(())
}

/// Hangs up a terminal: its process groups get SIGHUP, and after a grace
/// period whatever still runs in its session gets SIGKILL, background jobs
/// included, so the PTY closes.
fn kill(term: Term) {
    use smithay::reexports::rustix::process::{Pid, Signal, kill_process, kill_process_group};
    let Term {
        master,
        input,
        mut killer,
        pid,
        credit,
        ..
    } = term;
    credit.reset();
    let foreground = master
        .process_group_leader()
        .and_then(Pid::from_raw)
        .filter(|group| u32::try_from(group.as_raw_nonzero().get()).ok() != pid);
    drop(input);
    drop(master);
    // The shell leads its session, so its pid is its process group's.
    let groups: Vec<Pid> = pid
        .and_then(|pid| Pid::from_raw(pid as i32))
        .into_iter()
        .chain(foreground)
        .collect();
    for group in &groups {
        let _ = kill_process_group(*group, Signal::HUP);
    }
    let _ = killer.kill();
    thread::spawn(move || {
        thread::sleep(KILL_GRACE);
        // The shell leads the session: its members carry its pid.
        let members = pid.map(session_members).unwrap_or_default();
        for member in members.into_iter().filter_map(Pid::from_raw) {
            let _ = kill_process(member, Signal::KILL);
        }
        for group in groups {
            let _ = kill_process_group(group, Signal::KILL);
        }
    });
}

/// The processes of session `session`.
fn session_members(session: u32) -> Vec<i32> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| {
            fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
                // pid (comm) state ppid pgrp session …; comm may hold spaces.
                stat.rsplit_once(')')
                    .and_then(|(_, rest)| rest.split_whitespace().nth(3)?.parse::<u32>().ok())
                    == Some(session)
            })
        })
        .collect()
}

fn clamp(cols: u16, rows: u16) -> (u16, u16) {
    (cols.clamp(1, MAX_COLS), rows.clamp(1, MAX_ROWS))
}

fn resize(term: &mut Term, cols: u16, rows: u16) {
    let (cols, rows) = clamp(cols, rows);
    let size = PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    };
    // The client reports in-band resizes itself.
    let _ = term.terminal.resize(cols, rows);
    let _ = term.master.resize(size);
}

fn attach(
    daemon: &mut Daemon,
    client: u64,
    id: u64,
    cols: u16,
    rows: u16,
) -> Result<(Option<u32>, Vec<u8>), String> {
    let Some(term) = daemon.terms.get_mut(&id) else {
        return Err("no such terminal".into());
    };
    let previous = term.owner.replace(client);
    term.credit.reset();
    resize(term, cols, rows);
    term.info = Default::default();
    let pid = term.pid;
    let repaint = super::repaint::repaint(&term.terminal);
    if let Some(previous) = previous.filter(|c| *c != client) {
        daemon.send(previous, Frame::Message(Message::Detached { term: id }));
    }
    Ok((pid, repaint))
}

#[allow(clippy::too_many_arguments)]
fn spawn(
    shared: &Shared,
    daemon: &mut Daemon,
    client: u64,
    argv: &[String],
    cwd: &str,
    env: &HashMap<String, String>,
    cols: u16,
    rows: u16,
) -> Result<(u64, Option<u32>)> {
    let (cols, rows) = clamp(cols, rows);
    let pair = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .context("create a PTY")?;
    let mut command = match argv.split_first() {
        Some((program, args)) => {
            let mut command = CommandBuilder::new(program);
            command.args(args);
            command
        }
        None => CommandBuilder::new_default_prog(),
    };
    if let Some(dir) = expand(cwd).filter(|dir| dir.is_dir()) {
        command.cwd(dir);
    } else if let Some(home) = dirs::home_dir() {
        command.cwd(home);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    let id = daemon.next_term + 1;
    // `ratspace launch` in the terminal names it to the daemon.
    command.env("RATSPACE_HOST_TERM", id.to_string());
    let mut child = pair
        .slave
        .spawn_command(command)
        .context("start the program")?;
    drop(pair.slave);
    let pid = child.process_id();
    let killer = child.clone_killer();
    let reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    let (input, inputs) = mpsc::sync_channel::<Vec<u8>>(INPUT_QUEUE);
    thread::Builder::new()
        .name("ratspace-host-input".into())
        .spawn(move || {
            let mut writer = writer;
            for bytes in inputs {
                if writer
                    .write_all(&bytes)
                    .and_then(|()| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        })?;
    daemon.next_term = id;
    daemon.terms.insert(
        id,
        Term {
            master: pair.master,
            input,
            killer,
            pid,
            terminal: Terminal::new(cols, rows)?,
            owner: Some(client),
            origin: daemon.clients.get(&client).and_then(|c| c.origin.clone()),
            credit: Arc::default(),
            info: Default::default(),
        },
    );
    let shared = shared.clone();
    thread::Builder::new()
        .name("ratspace-host-output".into())
        .spawn(move || {
            relay(&shared, id, reader);
            let code = child.wait().ok().map(|status| status.exit_code());
            let mut daemon = lock(&shared);
            // Exited terminals are forgotten: one attached later is gone.
            let Some(term) = daemon.terms.remove(&id) else {
                return;
            };
            if let Some(owner) = term.owner {
                daemon.send(owner, Frame::Message(Message::Exited { term: id, code }));
            }
        })?;
    Ok((id, pid))
}

/// Feeds a terminal's output to the daemon's copy of its screen, and to the
/// client attached to it. Detached, the daemon answers the program's
/// queries itself; attached, the client does.
fn relay(shared: &Shared, id: u64, mut reader: Box<dyn Read + Send>) {
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        let bytes = &buffer[..count];
        let target = {
            let mut daemon = lock(shared);
            let Some(term) = daemon.terms.get_mut(&id) else {
                break;
            };
            let replies = term.terminal.process_output(bytes).unwrap_or_default();
            match term.owner {
                Some(owner) => {
                    let credit = term.credit.clone();
                    let generation = credit.generation();
                    daemon
                        .clients
                        .get(&owner)
                        .map(|c| (c.frames.clone(), credit, generation))
                }
                None => {
                    if !replies.is_empty() {
                        let _ = term.input.try_send(replies);
                    }
                    None
                }
            }
        };
        // Wait for the client outside the lock: a busy pane holds up only
        // its own terminal.
        if let Some((frames, credit, generation)) = target
            && credit.reserve(generation, count)
        {
            let _ = frames.send(Frame::Output(id, bytes.to_vec()));
        }
    }
}

fn expand(dir: &str) -> Option<PathBuf> {
    if dir == "~" {
        return dirs::home_dir();
    }
    if let Some(rest) = dir.strip_prefix("~/") {
        return dirs::home_dir().map(|home| home.join(rest));
    }
    (!dir.is_empty()).then(|| PathBuf::from(dir))
}

fn hostname() -> String {
    fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

/// Relays stdin and stdout to the daemon, starting it if needed: what
/// `ssh machine ratspace host bridge` runs.
pub(crate) fn bridge() -> Result<()> {
    let stream = super::connect_or_start()?;
    let mut upstream = stream.try_clone()?;
    let mut downstream = stream;
    let up = thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut upstream);
        let _ = upstream.shutdown(std::net::Shutdown::Write);
    });
    // Stdout is line buffered: flush each read, frames have no newlines.
    let mut stdout = io::stdout().lock();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match downstream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                if stdout
                    .write_all(&buffer[..count])
                    .and_then(|()| stdout.flush())
                    .is_err()
                {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    drop(up);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credit_waits_for_acks_and_wakes_for_a_new_owner() {
        let credit = Arc::new(Credit::default());
        let generation = credit.generation();
        assert!(credit.reserve(generation, WINDOW));
        // Full: a reader waits until the client acknowledges.
        let waiting = {
            let credit = credit.clone();
            thread::spawn(move || credit.reserve(generation, 10))
        };
        thread::sleep(Duration::from_millis(50));
        assert!(!waiting.is_finished());
        credit.ack(WINDOW as u64);
        assert!(waiting.join().unwrap());
        // Full again: a new owner wakes the reader, whose output is dropped.
        assert!(credit.reserve(generation, WINDOW));
        let waiting = {
            let credit = credit.clone();
            thread::spawn(move || credit.reserve(generation, 10))
        };
        thread::sleep(Duration::from_millis(50));
        credit.reset();
        assert!(!waiting.join().unwrap());
        assert!(credit.reserve(credit.generation(), 10));
    }

    #[test]
    fn finds_the_processes_of_a_session() {
        let own = std::fs::read_to_string("/proc/self/stat").unwrap();
        let session: u32 = own
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .nth(3)
            .unwrap()
            .parse()
            .unwrap();
        assert!(session_members(session).contains(&(std::process::id() as i32)));
    }
}
