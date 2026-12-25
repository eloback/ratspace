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

### Restore commands

A program can say what to run in its pane when the session is restored and its
terminal is gone, such as a command that resumes an agent's conversation:

```sh
ratspace restore -- my-agent --resume 1234
ratspace restore --clear          # start a shell again
ratspace restore --pane pane-3 -- htop
```

The command runs in the pane's last directory, on local desks. Panes of remote
desks start over with a shell on their machine.
