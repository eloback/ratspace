# Ratspace fork

This is a fork of [Ratspace](https://github.com/orhun/ratspace), a Wayland
compositor whose desktop is a terminal multiplexer. It keeps Ratspace's model
(panes, tabs, layouts, components and the JSON-RPC API) and builds a desktop on
top of it for working on several projects across several machines, with coding
agents running in many of the terminals.

The `fork` branch sits on top of upstream `main`. Every difference from
upstream is listed below, so it stays clear what the fork changes and what could
go upstream.

## Why a fork

Upstream Ratspace is a local, single-session desktop:

- Every pane is a PTY on the local machine. Panes have no idea of another host,
  and the title, working directory and components (Costs, Ports, Processes)
  read the local `/proc`.
- Tabs are one flat list. There is nothing above them to group the work of one
  project, or to keep the everyday desktop (browser, chat, media) apart from
  project work.
- Terminals live inside the compositor process. When the session ends they end
  too, and nothing is restored on the next start.
- Agents are detected for cost reporting, but there are no notifications when an
  agent finishes or waits for input, and no way to find one among many panes.

Terminal multiplexers such as tmux, zellij and herdr solve parts of this:
sessions on other machines, detach and reattach, workspaces with tabs, agent
status. Using one inside Ratspace means two layers of tabs, panes and keys, and
graphical windows that know nothing about the multiplexer's workspaces. The goal
of the fork is to give the window manager itself these features. Some of the
changes are large and opinionated (a host daemon, a web app), so they are
developed here instead of being proposed upstream right away.

## Objectives

1. **The whole desktop is organized in desks.** A desk groups tabs, panes and
   graphical windows. One local home desk is always there for everyday
   apps, and you switch between it and project desks with a fuzzy finder.
2. **Desks can live on other machines.** A project desk can be bound to a
   remote machine. Its terminals run there, and its graphical apps can too, but
   it feels like a local desk.
3. **Nothing is lost on restart or disconnect.** Desks, layouts and terminals
   come back after a restart, and remote terminals keep running while you're
   away.
4. **Agents are first-class.** You're told when an agent is done or blocked, and
   you can jump to any agent on any desk or machine.
5. **Reachable from a phone.** A small web app on a private network shows
   desks and agents and lets you answer an agent from a phone.
6. **Easy to install on NixOS.** The flake provides the package, a session
   entry and a NixOS module.

## Concepts

The fork calls its grouping a **desk**, since upstream already uses "Space"
for its canvas view (<kbd>Leader</kbd>+<kbd>Space</kbd>) and "workspace" for
the whole session in the API.

- **Machine**: the local host, or a remote host reached over SSH. Each machine
  runs a host daemon that owns its terminals.
- **Project**: a directory on a machine. Projects can be declared in the config
  or discovered.
- **Desk**: a named set of tabs, bound to a project (so to a machine and a
  working directory) or to no project (the home desk). **A project can have
  several desks**, for example one per feature or experiment. New panes in a
  desk open on its machine, in its working directory.
- **Tab** and **pane**: as in upstream, but scoped to a desk. `Leader+N` and the
  bar show the active desk's tabs only.

## Scope

Status: `[x]` done, `[~]` in progress, `[ ]` planned.

### Desks

- [x] Desks above tabs: each desk keeps its own tabs, layouts and focus, and
      the active desk decides which tabs are numbered, shown in the bar and
      reachable with `Leader+N`.
- [x] A home desk, local and without a project. It can be closed like any
      desk and is reopened with `HomeDesk`.
- [x] Several desks per project, each with its own name, tabs and layout.
- [x] Graphical windows belong to the desk of the pane that started them, so
      switching desks switches windows too.
- [x] A desk switcher component (`desks`): fuzzy search over open desks (most
      recently used first) and over projects, with each desk's machine and
      most urgent program status. Opening a project creates a new desk.
- [x] Desk actions: `NextDesk`, `PreviousDesk`, `LastDesk`, `HomeDesk`.
- [x] The bar shows the desk's name (and machine) before its tabs.
- [x] API and CLI: `desk.list`, `desk.get`, `desk.open`, `desk.focus`,
      `desk.rename`, `desk.set`, `desk.close`, `desk.meta`, `desk.projects`,
      `desk.machines`; desks in snapshots and events; `pane.focus`,
      `app.focus` and `tab.focus` switch desks when needed.
- [x] New tabs and splits start in the active pane's directory
      (`desks.inherit_cwd`) while it's inside the desk's, or the desk's.
- [x] Desks without a project: a `new-desk` component picks the machine, and
      a `desk-directory` component picks the desk's directory on that
      machine (Git checkouts first) and its name, after it's open. The home
      desk's name comes from `desks.home_name`.
- [x] Per-tab and per-desk layout defaults in the config (`[layout]`, and
      `layout` on projects), and `ratspace run --tab N`, replacing the
      `RATSPACE_SCROLLING_TABS` variable and `@N` labels carried from earlier
      patches.

### Machines

- [x] Machines in the config (name, SSH destination and arguments), plus the
      local machine. Projects in the config or found under `project_roots`.
- [x] Panes in a desk bound to a remote machine run there (over `ssh -t` for
      now), in the desk's directory. Splits and new tabs stay on that machine.
- [x] Terminals of remote desks run in the machine's host daemon, reached over
      `ssh machine ratspace host bridge` (`transport = "auto" | "host" | "ssh"`),
      falling back to plain `ssh -t` where Ratspace isn't installed.
- [x] Pane titles and working directories come from the machine the pane runs
      on, not from the local `ssh` process.
- [x] Remote machines show as unreachable instead of failing when they are
      offline. Their terminals reconnect when they come back, and restored
      ones wait for their machine.

### Session restore

- [x] A host daemon (`ratspace host`) that owns the PTYs of a machine. The
      compositor attaches to the local daemon (`[session] host`) and, over
      SSH, to remote ones. Terminals survive a compositor restart, a lost
      connection or logging out.
- [x] Desks, tabs, layouts, floating panes and each pane's directory and
      host terminal are saved (`[session] restore`), and restored on the next
      start: running terminals are attached again and repainted, the others
      start over in their directories. Pane and desk IDs are kept. Floating
      panes' positions are not kept yet.
- [x] Graphical apps that were open are started again where it makes sense (a
      per-app rule, `[session] apps`), since their windows can't survive the
      compositor.
- [x] Restore hooks, so a pane running an agent can resume that agent's session
      instead of starting a plain shell: `ratspace restore -- CMD...` sets
      what runs in the pane when its terminal is gone.

### Graphical apps from remote machines

- [x] Graphical apps started in a remote desk run on that machine and show
      locally through [waypipe](https://gitlab.freedesktop.org/mstoeckl/waypipe),
      joining the pane that started them like local apps do: `ratspace launch`
      in a remote shell asks its host daemon, which asks the Ratspace showing
      the terminal (opt-in per machine with `gui = true`).
- [x] A choice between running an app remotely or locally: `ratspace launch`
      runs it where the desk lives, `--local` here; `app.launch` in the API.
- [ ] Apps started in a remote shell without `ratspace launch` (a
      `WAYLAND_DISPLAY` forwarded into remote terminals).

### Agents

- [x] An agent status for each pane: working, needs input (blocked), done or
      idle. `ratspace hook claude|codex` turns the agents' own hooks (Claude
      Code hooks, Codex notify) into status, and a Claude session's start sets
      the pane's restore command to resume it. Known agents without hooks are
      still listed in the agents panel, by their command.
- [x] Status for remote panes too: OSC 7501 reports pass through the host
      daemon like any output, and are repainted on attach.
- [x] Notifications when an agent finishes or needs input, through the desktop
      notification daemon (`[notifications]`), and a badge on the bar's desk
      chip and in the desk switcher. Clicking a notification focuses the pane.
- [x] An agents panel (`agents` component, leader+g): every agent on every
      desk and machine, with fuzzy search and a status filter. Picking one
      focuses its pane and switches desk when needed.
- [x] Agent events in the API: status changes show up in `events.subscribe`
      (the pane's `statuses`) and in the timeline, and panes carry their title.

### Web app

- [x] A small web app, optimized for phones (`ratspace web`, started by
      Ratspace with `[web] enabled`): desks, agents and their status, a
      terminal view of any pane, and typing into it to answer an agent.
- [x] Notifications in the web app while the page is open.
- [ ] Notifications with the page closed (web push).
- [x] Listens only on an address you choose (meant for a private network such as
      a VPN), never on all interfaces, and requires a token or pairing.

### Extension points for later

These are needed by plugins planned later, not by the core features above:

- [x] Desk metadata: arbitrary labels and key-value data on a desk, kept with
      the saved session and exposed in the API (`desk.meta`), so a plugin can
      attach tasks or notes to desks.
- [x] Archive and restore desks: an archived desk keeps its layout, metadata
      and agent sessions, closes its terminals, and can be reopened later with
      its agents resumed (`ratspace desk archive|archived|unarchive|discard`).
- [x] Lifecycle events (desk created, archived, restored, closed) for plugins.

### Nix

- [x] `flake.nix` with `packages.<system>.{ratspace,ratspace-session}`,
      `overlays.default`, `nixosModules.default` (`programs.ratspace`: the
      package, a session entry for the display manager, a wrappable session
      command), `lib.buildComponent` for native components, a dev shell and a
      formatter.
- [x] Module options for the declared machines and projects, and for the web
      app (`programs.ratspace.{settings,machines,projects,web}`, written to
      `/etc/xdg/ratspace/ratspace.toml`).

## Differences from upstream

Changes that have landed on `fork`. The ones marked *upstream candidate* are
small, general fixes or features that could be proposed upstream as they are.

| Change | Kind |
| --- | --- |
| Input event times are sent in milliseconds, as Wayland expects (they were microseconds truncated to 32 bits, which wrap) | fix, upstream candidate |
| The TTY backend advertises linux-dmabuf, so GPU clients don't depend on wl_drm (unsupported on NVIDIA) | fix, upstream candidate |
| Explicit sync (`linux-drm-syncobj-v1`), and waiting for the fences of a DMA-BUF without it: windows were drawn before their GPU work was done, which flickers on NVIDIA | fix, upstream candidate |
| A click in an app's menu leaves the keyboard focus on its window: it went to the menu, which then closed, so "Copy image" in a browser's context menu was refused | fix, upstream candidate |
| Drag and drop gives the window under the cursor its own coordinates; it got the screen's, so drops missed every window away from the top left corner | fix, upstream candidate |
| No pointer motion before each scroll: it made Xwayland switch pointer devices, and Chromium over X11 dropped the scroll | fix, upstream candidate |
| Costs finds agents started through Nix wrappers (`.claude-wrapped`, `.codex-wrapped`) | fix, upstream candidate |
| Relative pointer motion and pointer constraints, so games can capture the mouse | feature, upstream candidate |
| `zwp_virtual_keyboard_v1`, so tools such as wtype can type | feature, upstream candidate |
| `[pointer] mouse_acceleration_profile = "flat"` for a flat libinput profile on mice | feature, upstream candidate |
| `ReloadConfig` action and `ratspace reload`: re-read key bindings and restart the bar in place | feature, upstream candidate |
| Fullscreen panes (`ToggleFullscreen` and client fullscreen requests) | feature, upstream candidate |
| `ToggleZoom`: the active pane fills its tab in any layout, terminal or app, and the zoom follows focus (Space still shows every pane) | feature, upstream candidate |
| A fullscreen window (a game's own request) is shown tiled while focus is on another pane of its tab, and fullscreen again when focus comes back; it used to keep covering the screen | fix, upstream candidate |
| Screen and window capture (`ext-image-copy-capture-v1`, `ext-foreign-toplevel-list-v1`): grim takes screenshots and xdg-desktop-portal-wlr shares the screen or one window, also when it is on another tab | feature, upstream candidate |
| Each top-level window opens in a pane of its own; `RATSPACE_WINDOW_SLOT` names the component that holds its place | feature, to be redesigned with desks |
| The API also opens root-owned executables, such as Nix store paths | feature |
| `ratspace-run-*` components start without a pane (pickers that open a pane only once something is picked) | feature, to be redesigned as a proper action |
| `scrolling-vertical` layout: the scrolling strip as a column | feature, upstream candidate |
| `pane.run` takes a `tab` number (`ratspace run --tab N`) | feature (replaced `@N` labels) |
| Tab layouts from the config (`[layout]`, per project) | feature (replaced `RATSPACE_SCROLLING_TABS`) |
| `flake.nix` | packaging |
| Desks, machines and projects ([docs](website/docs/desks.md)) | feature |
| Host daemon and session restore ([docs](website/docs/sessions.md)) | feature |

## Non-goals

- Running panes of one desk on different machines. A desk has one machine;
  SSH by hand from a pane for anything else.
- Exposing the web app to the public internet.
- Replacing the terminal emulator or the component SDK.

## Order of work

1. Desks and the desk switcher.
2. The host daemon, with local terminals moved into it, then session restore.
3. Remote machines through the host daemon, then waypipe for graphical apps.
4. Agent status, notifications and the agents panel.
5. The web app.
6. Desk metadata, archive and restore.

## Keeping up with upstream

`upstream` is the original repository. Merge `upstream/main` into `fork`
regularly, and rebase in-progress feature branches onto `fork`. Upstream
candidates are kept as self-contained commits so they can be proposed upstream
as they are.

## Using the flake

```nix
{
  inputs.ratspace.url = "path:/path/to/ratspace"; # or a git URL
  outputs = {nixpkgs, ratspace, ...}: {
    nixosConfigurations.host = nixpkgs.lib.nixosSystem {
      modules = [
        ratspace.nixosModules.default
        {
          programs.ratspace = {
            enable = true;
            settings.session = {host = true; restore = true;};
            machines.server = {ssh = "me@server.example"; gui = true;};
            projects.website = {path = "~/src/website"; machine = "server";};
            web.enable = true;
          };
        }
      ];
    };
  };
}
```

The options are written to `/etc/xdg/ratspace/ratspace.toml`. A user's
`~/.config/ratspace/ratspace.toml` is read instead when it exists.

`nix develop` opens a shell with the Rust toolchain and the native libraries.
