use std::{
    collections::{HashMap, VecDeque},
    env,
    ffi::OsStr,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::net::UnixStream,
    },
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
};

use anyhow::{Context, Result, anyhow};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use smithay::reexports::rustix::{
    event::{PollFd, PollFlags, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    io::Errno,
};

use crate::config;

/// A pane's terminal: a PTY of the compositor's own, or one a host daemon
/// runs.
pub enum PtySession {
    Local(LocalPty),
    Hosted {
        pty: Box<crate::host::client::HostedPty>,
        /// How to start the terminal here if its machine can't be reached.
        fallback: Option<Box<Fallback>>,
    },
}

/// A local terminal to start in place of an unreachable remote one.
pub struct Fallback {
    wayland_display: std::ffi::OsString,
    environment: HashMap<String, String>,
    pane_id: String,
    argv: Vec<String>,
    cwd: PathBuf,
}

impl PtySession {
    /// Starts a terminal: on another machine's host daemon for a remote
    /// spec, in the local host daemon when it is enabled, else here.
    pub fn new(
        cols: u16,
        rows: u16,
        wayland_display: &OsStr,
        environment: &HashMap<String, String>,
        pane_id: &str,
        spec: Option<&CommandSpec>,
    ) -> Result<Self> {
        use crate::config::Transport;
        if let Some(spec) = spec
            && let Some(remote) = &spec.remote
            && remote.machine.transport != Transport::Ssh
            && (remote.machine.transport == Transport::Host
                || crate::host::client::worth_trying(&remote.machine))
        {
            // Only what describes the terminal goes to another machine.
            let mut env: HashMap<String, String> = environment
                .iter()
                .filter(|(name, _)| matches!(name.as_str(), "TERM" | "COLORTERM" | "TERM_PROGRAM"))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            // Programs there can tell they run in Ratspace, which reads
            // their status reports (OSC 7501).
            env.insert("RATSPACE_REMOTE".into(), remote.machine.name.clone());
            let pty = crate::host::client::HostedPty::remote(
                &remote.machine,
                remote.term,
                remote.instance.clone(),
                remote.argv.clone(),
                remote.cwd.clone(),
                env,
                cols,
                rows,
                remote.machine.transport == Transport::Host,
            );
            let fallback = (remote.machine.transport == Transport::Auto).then(|| {
                Box::new(Fallback {
                    wayland_display: wayland_display.to_owned(),
                    environment: environment.clone(),
                    pane_id: pane_id.to_owned(),
                    argv: spec.argv.clone(),
                    cwd: spec.cwd.clone(),
                })
            });
            return Ok(Self::Hosted {
                pty: Box::new(pty),
                fallback,
            });
        }
        Self::start(cols, rows, wayland_display, environment, pane_id, spec)
    }

    /// Starts a terminal on this machine.
    fn start(
        cols: u16,
        rows: u16,
        wayland_display: &OsStr,
        environment: &HashMap<String, String>,
        pane_id: &str,
        spec: Option<&CommandSpec>,
    ) -> Result<Self> {
        if crate::host::enabled() {
            let mut env = environment.clone();
            env.insert(
                config::WAYLAND_DISPLAY.into(),
                wayland_display.to_string_lossy().into_owned(),
            );
            env.insert("RATSPACE_PANE".into(), pane_id.into());
            let (argv, cwd) = match spec {
                Some(spec) => (spec.argv.clone(), spec.cwd.to_string_lossy().into_owned()),
                None => (Vec::new(), "~".into()),
            };
            match crate::host::client::HostedPty::create_local(argv, cwd, env, cols, rows) {
                Ok(pty) => {
                    return Ok(Self::Hosted {
                        pty: Box::new(pty),
                        fallback: None,
                    });
                }
                // Never leave the user without a shell.
                Err(error) => eprintln!("ratspace: {error:#}; starting the terminal locally"),
            }
        }
        LocalPty::new(cols, rows, wayland_display, environment, pane_id, spec).map(Self::Local)
    }

    /// A terminal the local host daemon already runs.
    pub(crate) fn attach_local(
        term: u64,
        instance: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        Ok(Self::Hosted {
            pty: Box::new(crate::host::client::HostedPty::attach_local(
                term, instance, cols, rows,
            )?),
            fallback: None,
        })
    }

    pub fn process_id(&self) -> Option<u32> {
        match self {
            Self::Local(pty) => pty.process_id(),
            Self::Hosted { pty, .. } => pty.process_id(),
        }
    }

    pub fn foreground_pid(&self) -> Option<u32> {
        match self {
            Self::Local(pty) => pty.foreground_pid(),
            Self::Hosted { pty, .. } => pty.foreground_pid(),
        }
    }

    /// Graphical apps programs in a terminal on another machine asked for.
    pub(crate) fn take_launches(&mut self) -> Vec<(Vec<String>, String)> {
        match self {
            Self::Local(_) => Vec::new(),
            Self::Hosted { pty, .. } => pty.take_launches(),
        }
    }

    /// Whether the last output was a host daemon's repaint, not new output.
    pub(crate) fn replayed(&self) -> bool {
        self.hosted().is_some_and(|pty| pty.replayed())
    }

    pub(crate) fn hosted(&self) -> Option<&crate::host::client::HostedPty> {
        match self {
            Self::Local(_) => None,
            Self::Hosted { pty, .. } => Some(pty),
        }
    }

    pub(crate) fn has_input_capacity(&self, len: usize) -> bool {
        match self {
            Self::Local(pty) => pty.has_input_capacity(len),
            Self::Hosted { .. } => len <= 16 * 1024 * 1024,
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        match self {
            Self::Local(pty) => pty.write(bytes),
            Self::Hosted { pty, .. } => {
                pty.write(bytes);
                Ok(())
            }
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<()> {
        match self {
            Self::Local(pty) => pty.resize(cols, rows),
            Self::Hosted { pty, .. } => {
                pty.resize(cols, rows);
                Ok(())
            }
        }
    }

    pub fn poll_output(&mut self) -> OutputPoll {
        use crate::host::client::HostedPoll;
        let Self::Hosted { pty, fallback } = self else {
            let Self::Local(pty) = self else {
                unreachable!()
            };
            return pty.poll_output();
        };
        match pty.poll() {
            HostedPoll::Data(bytes) => OutputPoll::Data(bytes),
            HostedPoll::Empty => OutputPoll::Empty,
            HostedPoll::Closed => OutputPoll::Closed,
            HostedPoll::Unreachable(error) => {
                let (cols, rows) = pty.size();
                let notice = |text: String| {
                    OutputPoll::Data(format!("\x1b[0;2m[ratspace] {text}\x1b[0m\r\n").into_bytes())
                };
                let Some(fallback) = fallback.take() else {
                    return notice(format!("{error:#}"));
                };
                let spec = CommandSpec {
                    argv: fallback.argv,
                    cwd: fallback.cwd,
                    label: None,
                    remote: None,
                };
                match Self::start(
                    cols,
                    rows,
                    &fallback.wayland_display,
                    &fallback.environment,
                    &fallback.pane_id,
                    Some(&spec),
                ) {
                    Ok(local) => {
                        *self = local;
                        notice(format!("{error:#}; using plain ssh"))
                    }
                    Err(start) => notice(format!("{error:#}; {start:#}")),
                }
            }
        }
    }

    pub fn wait(&mut self) -> Result<u32> {
        match self {
            Self::Local(pty) => pty.wait(),
            Self::Hosted { pty, .. } => Ok(pty.exit_code()),
        }
    }

    pub fn close(self) -> JoinHandle<()> {
        match self {
            Self::Local(pty) => pty.close(),
            Self::Hosted { pty, .. } => {
                (*pty).kill();
                thread::spawn(|| {})
            }
        }
    }
}

/// Owns the shell PTY and relays its output to the app loop.
pub struct LocalPty {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    pending_input: VecDeque<u8>,
    output: Receiver<Vec<u8>>,
    reader_thread: Option<JoinHandle<()>>,
    cancel_reader: Option<UnixStream>,
    child: ChildGuard,
}

/// The result of polling the shell PTY's output queue.
pub enum OutputPoll {
    /// A native component provided a new frame.
    Redraw,
    /// Bytes are available to parse and render.
    Data(Vec<u8>),
    /// The reader has no new bytes yet.
    Empty,
    /// The shell closed its PTY output.
    Closed,
}

#[derive(serde::Deserialize)]
pub(crate) struct CommandSpec {
    pub argv: Vec<String>,
    pub cwd: std::path::PathBuf,
    pub label: Option<String>,
    /// Run on another machine's host daemon, falling back to `argv` here.
    #[serde(skip)]
    pub remote: Option<Remote>,
}

/// A terminal for another machine's host daemon.
pub(crate) struct Remote {
    pub machine: crate::config::MachineConfig,
    /// The directory there; "~" is the home directory.
    pub cwd: String,
    /// The program to run there; empty for the login shell.
    pub argv: Vec<String>,
    /// A terminal of the machine's daemon to attach to first, and the
    /// daemon run it belongs to.
    pub term: Option<u64>,
    pub instance: Option<String>,
}

impl LocalPty {
    pub fn process_id(&self) -> Option<u32> {
        self.child.child.process_id()
    }

    /// Prefer the foreground job when the shell is running an editor or agent.
    pub fn foreground_pid(&self) -> Option<u32> {
        self.master
            .process_group_leader()
            .and_then(|pid| u32::try_from(pid).ok())
            .filter(|pid| *pid > 0)
    }

    /// Starts the selected shell at the requested terminal size.
    pub fn new(
        cols: u16,
        rows: u16,
        wayland_display: &OsStr,
        environment: &HashMap<String, String>,
        pane_id: &str,
        spec: Option<&CommandSpec>,
    ) -> Result<Self> {
        let pty = native_pty_system();
        let pair = pty
            .openpty(Self::pty_size(cols, rows))
            .context("create shell PTY")?;
        let reader = pair.master.try_clone_reader().context("open PTY reader")?;
        let raw_fd = pair.master.as_raw_fd().context("get PTY file descriptor")?;
        // The master owns this descriptor throughout duplication.
        let reader_fd = unsafe { BorrowedFd::borrow_raw(raw_fd) }
            .try_clone_to_owned()
            .context("duplicate PTY file descriptor")?;
        // The writer and reader are duplicates of the same master. Never let a
        // paste block rendering while the child is busy or its output queue is full.
        fcntl_setfl(&reader_fd, fcntl_getfl(&reader_fd)? | OFlags::NONBLOCK)
            .context("set nonblocking PTY I/O")?;
        let (cancel_read, cancel_write) =
            UnixStream::pair().context("create PTY cancellation signal")?;
        let writer = pair.master.take_writer().context("open PTY writer")?;
        let mut command = if let Some(spec) = spec
            && !spec.argv.is_empty()
        {
            let mut command = CommandBuilder::new(&spec.argv[0]);
            command.args(&spec.argv[1..]);
            command.cwd(&spec.cwd);
            command
        } else if let Some(spec) = spec {
            // No argv: the user's shell, in the requested directory.
            let mut command = CommandBuilder::new_default_prog();
            anyhow::ensure!(
                !Self::is_current_executable(Path::new(&command.get_shell())),
                "the user's default shell points to Ratspace; choose a different default shell"
            );
            command.cwd(&spec.cwd);
            command
        } else {
            let command = CommandBuilder::new_default_prog();
            anyhow::ensure!(
                !Self::is_current_executable(Path::new(&command.get_shell())),
                "the user's default shell points to Ratspace; choose a different default shell"
            );
            command
        };
        for (name, value) in environment {
            command.env(name, value);
        }
        command.env(config::WAYLAND_DISPLAY, wayland_display);
        command.env("RATSPACE_PANE", pane_id);
        let child = pair
            .slave
            .spawn_command(command)
            .context("start shell in PTY")?;
        drop(pair.slave);
        let child = ChildGuard::new(child);

        // Backpressure a noisy shell instead of building an unbounded output queue.
        let (output_tx, output) = mpsc::sync_channel(64);
        let reader_thread = thread::Builder::new()
            .name("ratspace-pty-reader".into())
            .spawn(move || relay_output(reader, reader_fd, cancel_read, output_tx))
            .context("start PTY reader")?;

        Ok(Self {
            master: pair.master,
            writer,
            pending_input: VecDeque::new(),
            output,
            reader_thread: Some(reader_thread),
            cancel_reader: Some(cancel_write),
            child,
        })
    }

    pub(crate) fn has_input_capacity(&self, len: usize) -> bool {
        self.pending_input.len().saturating_add(len) <= 16 * 1024 * 1024
    }

    /// Sends input or emulator replies to the shell.
    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        // Preserve the order of keystrokes, paste frames and terminal replies.
        if !self.has_input_capacity(bytes.len()) {
            return Ok(());
        }
        let written = if self.pending_input.is_empty() {
            write_ready(&mut self.writer, bytes).context("write to shell PTY")?
        } else {
            0
        };
        self.pending_input.extend(&bytes[written..]);
        Ok(())
    }

    /// Updates the shell's PTY dimensions.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        self.master
            .resize(Self::pty_size(cols, rows))
            .context("resize shell PTY")
    }

    /// Reads one queued output chunk without blocking.
    pub fn poll_output(&mut self) -> OutputPoll {
        if !self.pending_input.is_empty() {
            // The reader reports EOF on hangup. Discard any undeliverable tail.
            match write_ready(&mut self.writer, self.pending_input.as_slices().0) {
                Ok(n) => {
                    self.pending_input.drain(..n);
                }
                Err(_) => self.pending_input.clear(),
            }
            if self.pending_input.is_empty() && self.pending_input.capacity() > 65536 {
                self.pending_input = VecDeque::new();
            }
        }
        match self.output.try_recv() {
            Ok(bytes) => OutputPoll::Data(bytes),
            Err(TryRecvError::Empty) => OutputPoll::Empty,
            // Closing the slave file descriptors does not imply the child has exited.
            // Never wait on a still-running program in the compositor loop.
            Err(TryRecvError::Disconnected) => match self.child.child.try_wait() {
                Ok(None) => OutputPoll::Empty,
                _ => OutputPoll::Closed,
            },
        }
    }

    /// Waits for the shell and reaps the PTY reader thread.
    pub fn wait(&mut self) -> Result<u32> {
        let code = self.child.wait()?;
        if let Some(reader_thread) = self.reader_thread.take() {
            reader_thread
                .join()
                .map_err(|_| anyhow!("PTY reader thread panicked"))?;
        }
        Ok(code)
    }

    /// Stop a live PTY and reap its shell without delaying input or rendering.
    pub fn close(self) -> JoinHandle<()> {
        let Self {
            master,
            writer,
            pending_input: _,
            output,
            reader_thread,
            cancel_reader,
            mut child,
        } = self;
        // Wake a reader blocked either in poll or in the bounded output queue.
        drop(output);
        drop(cancel_reader);
        drop(writer);
        drop(master);
        // Deliver the hangup before Ratspace can exit after closing its last pane.
        let _ = child.child.clone_killer().kill();
        thread::spawn(move || {
            let _ = child.child.kill();
            let _ = child.wait();
            if let Some(reader) = reader_thread {
                let _ = reader.join();
            }
        })
    }

    /// Builds a PTY size with nonzero cell dimensions.
    fn pty_size(cols: u16, rows: u16) -> PtySize {
        PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        }
    }

    /// Checks whether a shell path resolves to the current Ratspace executable.
    fn is_current_executable(shell: &Path) -> bool {
        let Ok(current) = env::current_exe() else {
            return false;
        };
        let Some(shell) = Self::resolve_program(shell) else {
            return false;
        };
        Self::same_path(&current, &shell)
    }

    /// Resolves a program name through PATH when it has no directory component.
    fn resolve_program(program: &Path) -> Option<PathBuf> {
        if program.components().count() > 1 {
            return Some(program.to_path_buf());
        }
        env::split_paths(&env::var_os("PATH")?)
            .map(|directory| directory.join(program))
            .find(|path| path.is_file())
    }

    /// Compares paths after canonicalization when possible.
    fn same_path(left: &Path, right: &Path) -> bool {
        match (left.canonicalize(), right.canonicalize()) {
            (Ok(left), Ok(right)) => left == right,
            _ => left == right,
        }
    }
}

fn write_ready(writer: &mut impl Write, bytes: &[u8]) -> io::Result<usize> {
    match writer.write(&bytes[..bytes.len().min(65536)]) {
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(0)
        }
        result => result,
    }
}

/// Relay PTY output until EOF or the pane is closed.
fn relay_output(
    mut reader: impl Read,
    reader_fd: impl AsFd,
    cancel_read: impl AsFd,
    output: SyncSender<Vec<u8>>,
) {
    let mut buffer = [0_u8; 8192];
    let mut fds = [
        PollFd::new(&reader_fd, PollFlags::IN),
        PollFd::new(&cancel_read, PollFlags::IN),
    ];
    loop {
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => break,
        }
        if !fds[1].revents().is_empty() {
            break;
        }
        if fds[0].revents().is_empty() {
            continue;
        }
        match reader.read(&mut buffer) {
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Ok(0) | Err(_) => break,
            Ok(count) => {
                if output.send(buffer[..count].to_vec()).is_err() {
                    break;
                }
            }
        }
    }
}

struct ChildGuard {
    child: Box<dyn Child + Send + Sync>,
    waited: bool,
}

impl ChildGuard {
    fn new(child: Box<dyn Child + Send + Sync>) -> Self {
        Self {
            child,
            waited: false,
        }
    }

    fn wait(&mut self) -> Result<u32> {
        let status = self.child.wait().context("wait for shell")?;
        self.waited = true;
        Ok(status.exit_code())
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !self.waited {
            let _ = self.child.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn relay_stops_on_cancel_with_pty_still_open() {
        let (reader, mut writer) = UnixStream::pair().unwrap();
        let reader_fd = reader.try_clone().unwrap();
        let (cancel_read, cancel_write) = UnixStream::pair().unwrap();
        let (output_tx, output) = mpsc::sync_channel(1);
        let (done_tx, done) = mpsc::channel();
        let thread = thread::spawn(move || {
            relay_output(reader, reader_fd, cancel_read, output_tx);
            done_tx.send(()).unwrap();
        });

        writer.write_all(b"hello").unwrap();
        assert_eq!(
            output.recv_timeout(Duration::from_secs(2)).unwrap(),
            b"hello"
        );
        drop(cancel_write);
        done.recv_timeout(Duration::from_secs(2)).unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn relay_stops_when_output_receiver_is_dropped() {
        let (reader, mut writer) = UnixStream::pair().unwrap();
        let reader_fd = reader.try_clone().unwrap();
        let (cancel_read, _cancel_write) = UnixStream::pair().unwrap();
        let (output_tx, output) = mpsc::sync_channel(0);
        let (done_tx, done) = mpsc::channel();
        let thread = thread::spawn(move || {
            relay_output(reader, reader_fd, cancel_read, output_tx);
            done_tx.send(()).unwrap();
        });

        writer.write_all(b"hello").unwrap();
        drop(output);
        done.recv_timeout(Duration::from_secs(2)).unwrap();
        thread.join().unwrap();
    }
}
