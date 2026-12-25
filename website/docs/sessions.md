# Sessions

Ratspace can keep terminals running when it stops, and put desks, tabs and
layouts back when it starts again. Both are off by default:

```toml
[session]
host = true    # run terminals in the host daemon, so they outlive Ratspace
restore = true # save desks, tabs and layouts, and restore them at startup
```

## The host daemon

With `host = true`, new terminals run in `ratspace host`, a daemon started on
demand (one per user and machine) in a session of its own. Ratspace attaches to
its terminals over `$XDG_RUNTIME_DIR/ratspace-host/host.sock`. When Ratspace
stops, crashes or the session ends, the programs keep running; the daemon keeps
each screen and its scrollback, and repaints them when Ratspace attaches again.

While no compositor is attached, the daemon answers the terminal queries
programs send (cursor position, device attributes), so they don't hang.

The daemon exits on its own once it has no terminals and no clients for 30
seconds.

```sh
ratspace host list   # the daemon's terminals: attached, detached or exited
ratspace host stop   # stop the daemon, hanging up every terminal it runs
```

Shells in the daemon find the running Ratspace through
`$XDG_RUNTIME_DIR/ratspace-host/compositor.sock`, which each Ratspace started
with `host = true` points at its own API socket, so `ratspace` commands keep
working in a shell that outlived the compositor it started in.

If the daemon can't be started, terminals start in Ratspace as usual.

## Restoring a session

With `restore = true`, Ratspace writes `$XDG_STATE_HOME/ratspace/session.json`
(`~/.local/state/ratspace/session.json`) whenever the session changes, at most
every two seconds, and when it stops. On the next start it puts back:

- every desk, with its name, project, machine, directory and metadata, and its
  ID;
- each desk's tabs, their layouts and the focused pane;
- each terminal pane, with its pane ID, so `RATSPACE_PANE` stays valid.

A pane whose terminal the host daemon still runs is attached to it again.
Otherwise, it starts over in its last directory: a shell, or its restore command.
Components are not restored.

Ratspace saves the session on SIGTERM, SIGINT and SIGHUP too, as when you quit
it. Terminals the daemon runs that no restored pane shows, such as one opened
just before a crash, are hung up after a restore.

Without `restore`, nothing would attach the terminals again, so they end with
Ratspace, on other machines too. A terminal on another machine still survives a
lost connection.

### Restore commands

A program can say what to run in its pane when the session is restored and its
terminal is gone, such as a command that resumes an agent's conversation:

```sh
ratspace restore -- my-agent --resume 1234
ratspace restore --clear          # start a shell again
ratspace restore --pane pane-3 -- htop
```

The command runs in the pane's last directory. On a remote desk it runs through
the machine's host daemon; over plain SSH, the pane starts over with a shell.

[Agent hooks](agents.md) set the restore command of a pane running Claude
Code by themselves.

## Graphical apps

Windows can't outlive Ratspace, so a restored session has none. The config
can start apps again: for each saved window whose app ID matches a rule, the
rule's command runs for the pane the window belonged to, as
`ratspace launch` would (on a remote desk's machine through waypipe, if the
machine has `gui = true`).

```toml
[session]
restore = true
apps = [
  { app_id = "org.mozilla.firefox", command = ["firefox"] },
  { app_id = "org.pwmt.zathura", command = ["zathura"] },
]
```

`ratspace app list` shows the app IDs of open windows. Only windows of
apps with a rule are saved. Each app starts once, for the first pane it had
a window in (a second start would only add a window to the first), and an
app started with `ratspace launch --local` on a remote desk starts here
again. Only Wayland windows have app IDs: X11 apps aren't saved.
