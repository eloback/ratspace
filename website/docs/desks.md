# Desks

A desk is a set of tabs with its own panes and windows. Ratspace starts on
the **home** desk. Open a desk for each thing you work on and switch
between them: each desk keeps its own tabs, layout, focus and apps.

A desk can be opened for a **project** (a directory), and on another
**machine**. New terminals in that desk start in the project's directory, on
that machine. A project can have several desks, for example one per task.

| Key | Action |
| --- | --- |
| <kbd>Leader</kbd>+<kbd>D</kbd> | Switch desks, or open one for a project |
| <kbd>Leader</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd> | New desk: pick the machine it runs on |
| <kbd>Leader</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> | Set this desk's directory and name |
| <kbd>Leader</kbd>+<kbd>Tab</kbd> | Go back to the previous desk |
| <kbd>Leader</kbd>+<kbd>.</kbd> / <kbd>,</kbd> | Next or previous desk |
| <kbd>Leader</kbd>+<kbd>`</kbd> | The home desk |

<kbd>Leader</kbd>+<kbd>1</kbd> to <kbd>9</kbd>, new tabs and the tab bar work
within the active desk. Once there's more than one desk, the bar shows the
desk's name before its tabs.

When a desk's last pane closes, the desk closes and Ratspace returns to the
desk you used before it. The home desk can be closed too; <kbd>Leader</kbd>+<kbd>`</kbd>
opens it again.

## Desks without a project

A desk doesn't need a project up front. <kbd>Leader</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd>
asks which machine it runs on (this one, or one from `[[machines]]`) and
opens it with one terminal in that machine's home directory, named after the
machine.

When you know what you'll work on, <kbd>Leader</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>
(the `desk-directory` component) lists the directories on the desk's
machine, five levels under its home, Git checkouts first (marked ●); it needs
GNU find there. Type to
filter, or type a path (`/srv/x`, `~/new`) the list misses. Then edit the
desk's name, by default the directory's last part, and press Enter. From then
on, new tabs and splits in the desk start in that directory. The terminals
already open stay where they are.

With `inherit_cwd`, a new terminal starts where the active pane is only while
that's inside the desk's directory. A pane that went elsewhere (or the first
terminal, still at home) gives the desk's directory.

The home desk is the one for what every desk shares, such as a browser or
games: it stays on this machine and has no directory. Its name comes from
`[desks] home_name` ("home" by default), so it can't be renamed.

Directories on another machine can't contain `'` or `\`: they go through
that machine's login shell, and shells such as fish read those differently
inside quotes. Commands `ratspace launch` starts there have the same limit.

```sh
ratspace desk set --cwd '~/src/website' --name website   # the active desk; quoted, so ~ is the desk machine's home
ratspace desk set desk-3 --name experiment
```

## Projects and machines

The switcher lists open desks first, the most recently used at the top, then
projects. Picking a project opens a new desk for it, even if one is open.

```toml
[desks]
inherit_cwd = true          # new tabs and splits start where the active pane is, inside the desk's directory
home_name = "home"          # the home desk's name
project_roots = ["~/src"]   # every Git checkout in ~/src is a project

[[machines]]
name = "server"
ssh = "me@server.example"   # defaults to the name
ssh_args = ["-p", "2222"]

[[projects]]
name = "website"
path = "~/src/website"      # "~/" is the home directory on that machine
machine = "server"          # omit for this machine
```

Terminals in a desk on another machine run in that machine's host daemon
(`ratspace host`, see [sessions](sessions.md)), reached over
`ssh <destination> ratspace host bridge`, one connection per machine, closed
30 s after its last terminal here. They keep running there while the
connection is down: the pane says so, reconnects with backoff and is repainted
when the machine answers again. Their titles show the directory and program on
that machine, and new tabs and splits start in the active pane's directory
there.

Components (the desk switcher, the explorer…) run on this machine: on a
desk of another machine they start in your home directory here. In a
terminal on another machine, `ratspace` can't reach this Ratspace, so
desk, pane and tab commands refuse to run there rather than reach a
Ratspace that machine may run itself. Use the keys instead. `ratspace
launch` works: it goes through the host daemon.

```toml
[[machines]]
name = "server"
transport = "auto"          # "host", "ssh" or "auto" (the default)
ratspace = "~/.nix-profile/bin/ratspace" # the command there, "ratspace" by default
```

- `auto` uses the machine's host daemon when Ratspace is installed there, and
  falls back to a plain `ssh -t` session otherwise (a machine whose daemon
  couldn't be reached isn't tried again for a minute).
- `host` always uses the daemon, and keeps retrying while the machine is down.
- `ssh` always uses a plain `ssh -t` session, which ends with the connection.

The daemon connection never prompts (`BatchMode`): set up keys and host keys
so `ssh <destination>` works without prompts. A plain SSH session can still
ask for a password. Terminals on another machine connect in the background, so
an unreachable machine never stalls the desktop.

## Graphical apps

`ratspace launch -- CMD` starts a graphical app where the desk lives. On a
remote desk it runs on that machine and shows here through
[waypipe](https://gitlab.freedesktop.org/mstoeckl/waypipe), in the pane's
directory there; elsewhere it runs here. Its windows belong to the pane it was
launched for, like windows of programs started in a local shell.

```toml
[[machines]]
name = "server"
gui = true                  # needs waypipe on both machines; off by default
```

```sh
ratspace launch -- firefox                    # in a remote desk's shell: runs on its machine
ratspace launch --local --pane pane-3 -- foot # from here: runs here, for that pane's desk
```

In a terminal on another machine, `ratspace launch` asks that machine's host
daemon, which passes the request to the Ratspace showing the terminal; it
needs Ratspace installed there. It returns once Ratspace has the request; if
the app can't start or fails, the pane says why. There, `--local` and
`--pane` are refused: another machine's programs can't start apps on this
one. From a launcher or a key binding here, `ratspace launch` (or the
`app.launch` API method) starts the app for the active pane's desk, in that
pane's directory.

With `gui = true`, programs on that machine can open windows here. Those
apps don't get the virtual keyboard or the background clipboard (the
protocols `wtype` and clipboard managers use), so they can't type into or
read other windows. Turn it on only for machines you trust with windows on
your screen.

## Tab layouts

New tabs start with the split layout. The config can choose another, for
all tabs or by tab number, and a project can choose its own for its desks:

```toml
[layout]
default = "split"               # split, master-stack, grid, scrolling or scrolling-vertical
tabs = { "3" = "scrolling" }    # tab 3 starts scrolling

[[projects]]
name = "website"
path = "~/src/website"
layout = { default = "grid" }   # its desks' tabs, before [layout]
```

<kbd>Leader</kbd>+<kbd>\\</kbd> still cycles a tab's layout.
`scrolling-vertical` stacks the panes in a column: the active pane is on top,
the next one below it, and a new pane opens above the one it was opened from,
which stays in view. `ratspace run --tab 3 -- CMD`
starts a command in a tab numbered 3, unless a tab has that number.

## From the CLI

```sh
ratspace desk list
ratspace desk open --project website
ratspace desk open --machine server --cwd '~/scratch' --name experiments
ratspace desk open --cwd .            # a desk for the current directory
ratspace desk focus website
ratspace desk rename desk-3 review
ratspace desk close review
ratspace desk projects

# Without leaving the active desk (for scripts and agents):
ratspace desk open --background --machine server --name build
ratspace run --desk build --label check -- cargo test
ratspace wait check; ratspace capture -b check
```

`run --desk` starts the command in a new tab of that desk, on the desk's
machine and in its directory unless `--cwd` names another one there. The skill
in `skills/ratspace` teaches coding agents to build, test and run sub-agents on
other machines this way.

## Archiving desks

Archiving a desk puts it away: its layout, metadata and the commands that
resume its agents (see [sessions](sessions.md)) are kept, and its terminals
end. Opening it again starts each pane with its resume command, or a shell
in its directory, on the same machine.

```sh
ratspace desk archive website       # by ID or name; the home desk can't be archived
ratspace desk archived              # archive IDs, names, panes and resume commands
ratspace desk unarchive 1798192518-website
ratspace desk unarchive --keep 1798192518-website   # keep the archive too
ratspace desk discard 1798192518-website
```

A window that asks to save its changes keeps its pane, and the desk, open
until you answer it. Opening an archive deletes it unless `--keep` is given
or a pane couldn't start. Archives are private files in
`$XDG_STATE_HOME/ratspace/desks`. Plugins can follow
desks through `desk.created`, `desk.closed`, `desk.archived` and
`desk.restored` events (see the [API reference](protocol.md#events)).

Desks accept names wherever they accept IDs. `ratspace desk meta` stores
small JSON values on a desk for scripts and plugins:

```sh
ratspace desk meta website --set task=42 --set note='"draft"'
ratspace desk meta website --unset note
```
