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

1. **The whole desktop is organized in spaces.** A space groups tabs, panes and
   graphical windows. One local desktop space is always there for everyday
   apps, and you switch between it and project spaces with a fuzzy finder.
2. **Spaces can live on other machines.** A project space can be bound to a
   remote machine. Its terminals run there, and its graphical apps can too, but
   it feels like a local space.
3. **Nothing is lost on restart or disconnect.** Spaces, layouts and terminals
   come back after a restart, and remote terminals keep running while you're
   away.
4. **Agents are first-class.** You're told when an agent is done or blocked, and
   you can jump to any agent on any space or machine.
5. **Reachable from a phone.** A small web app on a private network shows
   spaces and agents and lets you answer an agent from a phone.
6. **Easy to install on NixOS.** The flake provides the package, a session
   entry and a NixOS module.

## Concepts

- **Machine**: the local host, or a remote host reached over SSH. Each machine
  runs a host daemon that owns its terminals.
- **Project**: a directory on a machine. Projects can be declared in the config
  or discovered.
- **Space**: a named set of tabs, bound to a project (so to a machine and a
  working directory) or to no project (the desktop space). **A project can have
  several spaces**, for example one per feature or experiment. New panes in a
  space open on its machine, in its working directory.
- **Tab** and **pane**: as in upstream, but scoped to a space. `Leader+N` and the
  bar show the active space's tabs only.

## Scope

Status: `[x]` done, `[~]` in progress, `[ ]` planned.

### Spaces

- [ ] Spaces above tabs: each tab belongs to one space, and the active space
      decides which tabs are numbered, shown in the bar and reachable with
      `Leader+N`.
- [ ] A desktop space that always exists, is local and is never archived.
- [ ] Several spaces per project, each with its own name, tabs and layout.
- [ ] Graphical windows belong to the space of the pane that started them, so
      switching spaces switches windows too.
- [ ] A space switcher component: fuzzy search over open spaces and over
      projects (opening a project creates a new space for it), with each space's
      machine and agent state shown.
- [ ] API: `space.list`, `space.open`, `space.switch`, `space.rename`,
      `space.close`, plus events when spaces change.
- [ ] Per-tab and per-space layout defaults in the config, replacing the
      `RATSPACE_SCROLLING_TABS` variable and `@N` labels carried from earlier
      patches.

### Machines

- [ ] Machines in the config (name and SSH destination), plus the local machine.
- [ ] Panes in a space bound to a remote machine run there, in the space's
      directory. Splits and new tabs stay on that machine.
- [ ] Pane titles and working directories come from the machine the pane runs
      on, not from the local `ssh` process.
- [ ] Remote machines show as unreachable instead of failing when they are
      offline. Their spaces reconnect when they come back.

### Session restore

- [ ] A host daemon (`ratspace host`) that owns the PTYs of a machine. The
      compositor attaches to the local daemon and, over SSH, to remote ones.
      Terminals survive a compositor restart, a lost connection or logging out.
- [ ] Spaces, tabs, layouts, floating panes and each pane's directory and
      command are saved, and restored on the next start.
- [ ] Graphical apps that were open are started again where it makes sense (a
      per-app rule), since their windows can't survive the compositor.
- [ ] Restore hooks, so a pane running an agent can resume that agent's session
      instead of starting a plain shell.

### Graphical apps from remote machines

- [ ] Graphical apps started in a remote space run on that machine and show
      locally through [waypipe](https://gitlab.freedesktop.org/mstoeckl/waypipe),
      joining the pane that started them like local apps do.
- [ ] A per-space choice between running an app remotely or locally.

### Agents

- [ ] An agent status for each pane: working, needs input (blocked), done or
      idle. It is fed by the agents' own hooks (Claude Code hooks, Codex notify)
      through the API, with output heuristics as a fallback.
- [ ] Status for remote panes too, reported by each machine's host daemon.
- [ ] Notifications when an agent finishes or needs input, through the desktop
      notification daemon and a badge in the bar and the space switcher.
      Clicking a notification focuses the pane.
- [ ] An agents panel: every agent on every space and machine, with fuzzy search
      and a status filter. Picking one focuses its pane and switches space when
      needed.
- [ ] Agent events in the API (`events.subscribe`), so other tools can react.

### Web app

- [ ] The host daemon serves a small web app, optimized for phones: spaces,
      agents and their status, a terminal view of any pane, and typing into it
      to answer an agent.
- [ ] Notifications in the web app (web push or an open page).
- [ ] Listens only on an address you choose (meant for a private network such as
      a VPN), never on all interfaces by default, and requires a token or pairing.

### Extension points for later

These are needed by plugins planned later, not by the core features above:

- [ ] Space metadata: arbitrary labels and key-value data on a space, kept with
      the saved session and exposed in the API, so a plugin can attach tasks or
      notes to spaces.
- [ ] Archive and restore spaces: an archived space keeps its layout, metadata
      and agent sessions, closes its terminals, and can be reopened later with
      its agents resumed.
- [ ] Lifecycle events (space created, archived, restored, closed) for plugins.

### Nix

- [x] `flake.nix` with `packages.<system>.{ratspace,ratspace-session}`,
      `overlays.default`, `nixosModules.default` (`programs.ratspace`: the
      package, a session entry for the display manager, a wrappable session
      command), `lib.buildComponent` for native components, a dev shell and a
      formatter.
- [ ] Module options for the declared machines and projects, and for the web
      app.

## Differences from upstream

Changes that have landed on `fork`. The ones marked *upstream candidate* are
small, general fixes or features that could be proposed upstream as they are.

| Change | Kind |
| --- | --- |
| Input event times are sent in milliseconds, as Wayland expects (they were microseconds truncated to 32 bits, which wrap) | fix, upstream candidate |
| The TTY backend advertises linux-dmabuf, so GPU clients don't depend on wl_drm (unsupported on NVIDIA) | fix, upstream candidate |
| No pointer motion before each scroll: it made Xwayland switch pointer devices, and Chromium over X11 dropped the scroll | fix, upstream candidate |
| Costs finds agents started through Nix wrappers (`.claude-wrapped`, `.codex-wrapped`) | fix, upstream candidate |
| Relative pointer motion and pointer constraints, so games can capture the mouse | feature, upstream candidate |
| `zwp_virtual_keyboard_v1`, so tools such as wtype can type | feature, upstream candidate |
| `[pointer] mouse_acceleration_profile = "flat"` for a flat libinput profile on mice | feature, upstream candidate |
| `CycleWindows`: switch between the windows of a pane (a second window used to hide the first) | feature, upstream candidate |
| `ReloadConfig` action and `ratspace reload`: re-read key bindings and restart the bar in place | feature, upstream candidate |
| Fullscreen panes (`ToggleFullscreen` and client fullscreen requests) | feature, upstream candidate |
| `ratspace screenshot FILE [--region X Y W H]`, since there is no screencopy protocol | feature |
| Each top-level window opens in a pane of its own; `RATSPACE_WINDOW_SLOT` names the component that holds its place | feature, to be redesigned with spaces |
| The API also opens root-owned executables, such as Nix store paths | feature |
| `ratspace-run-*` components start without a pane (pickers that open a pane only once something is picked) | feature, to be redesigned as a proper action |
| `pane.run` labels ending in `@N` get tab number N | feature, to be replaced by spaces |
| Tabs listed in `RATSPACE_SCROLLING_TABS` start in the scrolling layout | feature, to be replaced by layout config |
| `flake.nix` | packaging |

## Non-goals

- Running panes of one space on different machines. A space has one machine;
  SSH by hand from a pane for anything else.
- Exposing the web app to the public internet.
- Replacing the terminal emulator or the component SDK.

## Order of work

1. Spaces and the space switcher (local only).
2. The host daemon, with local terminals moved into it, then session restore.
3. Remote machines through the host daemon, then waypipe for graphical apps.
4. Agent status, notifications and the agents panel.
5. The web app.
6. Space metadata, archive and restore.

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
        {programs.ratspace.enable = true;}
      ];
    };
  };
}
```

`nix develop` opens a shell with the Rust toolchain and the native libraries.
