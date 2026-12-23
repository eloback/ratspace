# Workspace API and CLI

Ratspace exposes the running desktop through a local Unix socket. Tabs, terminal
panes and Wayland windows can be listed, inspected and focused. Scripts can
launch commands, read screens, send input and open native components.

Start Ratspace as usual. The compositor starts the API automatically and owns
the socket until it exits. Run `ratspace --help` or `ratspace <command> --help`
for the available commands and options.

## CLI

Run these inside a Ratspace terminal or from another shell on the same machine.
If the CLI is outside your PATH, use `"$RATSPACE_BIN"` in Ratspace.

```sh
ratspace tab list
ratspace tab inspect
ratspace tab focus 2
ratspace pane list
ratspace pane inspect
ratspace pane focus pane-1
ratspace app list
ratspace app inspect app-1
ratspace app focus app-1
ratspace workspace snapshot --json
ratspace workspace snapshot --pane pane-1 --json
ratspace api list
ratspace ping
ratspace events
```

Pass `--json` to any command for machine-readable output. `events` always
prints one JSON object per line. The first line contains the initial `sequence`
and `workspace`. Following lines are JSON-RPC notifications with those fields
under `params`.

- `tab focus` accepts an existing tab's displayed number or its ID.
- `pane focus` reveals the terminal in that pane. `app focus` brings the chosen
  window forward. Both leave other panes' terminal visibility alone.
- In Space, focusing a tab pans to the tab. Focusing a pane or app centers it.
- `pane inspect` without an ID uses `RATSPACE_PANE` when connecting through
  `RATSPACE_SOCKET`. With `--socket` or automatic discovery it inspects the
  active pane of the selected instance.
- `tab inspect` and `app inspect` without an ID use the focused tab or app.

IDs such as `tab-1`, `pane-1` and `app-1` are stable for the lifetime of the
running Ratspace instance. They are not persistent across restarts. A tab's ID
is distinct from its displayed number, which may be reused after a tab closes.

Each shell started by Ratspace receives `RATSPACE_BIN`, `RATSPACE_SOCKET` and
`RATSPACE_PANE`.
An explicit `--socket PATH` takes precedence over `RATSPACE_SOCKET`. Without
either, the CLI discovers a running instance in `$XDG_RUNTIME_DIR` (or `/tmp`
if the runtime path is unavailable, non-UTF-8, or too long for a Unix socket).
If several are running, select one explicitly. The socket's parent directory
is private (0700) and the socket is owner-only (0600). Processes running as
the same user can read terminal screens, send keystrokes, start commands
and launch components. Treat socket access as permission to run code as your desktop user.
Keep the socket private and only run trusted components.

`workspace.snapshot` accepts an optional pane `id`. The compositor returns only
that pane, its apps, and its tab with just that pane in the membership list.
A closed pane returns empty lists. App records include the Wayland client's
`pid` when available. `frontmost` identifies the top app in each pane, and is
false when the shell is visible over it.

## Drive a terminal

```sh
ratspace run --label tests -- bash -c 'echo "Run tests?"; read -r answer; echo "Received $answer"; test "$answer" = y'
ratspace capture -b tests
ratspace send -b tests --submit y
ratspace wait tests --timeout 30
ratspace capture -b tests
```

`run` creates a real PTY in a new tab. It passes the argument vector
directly to the executable. Use `--cwd DIR` to override the caller's
directory. The printed pane ID can replace the label in these commands.
Labels are unique among running commands, limited to 96 bytes and cannot
start with `pane-`. On reuse, the live command wins. Keep the ID to refer
to a specific run.

`capture` reads the current visible text, including a scrolled viewport,
or the latest component frame. It can be empty before the program draws.
A graphical app's pixels are outside this API. Sending input to its pane
targets the terminal underneath, regardless of desktop focus.

```sh
ratspace send -b pane-1 'printf hello'
ratspace send -b pane-1 --key Enter
ratspace send -b pane-1 --key ctrl+c
ratspace component pick --pane pane-1
ratspace mode space --fit
```

Text must be a single line without control characters. Use `--submit` for
Enter or `--key` for a named key including modifiers. Component panes accept
keys only. A successful send means the input was queued. It does not imply
the program has processed it. Screen text is never included in workspace
events. Treat captures as potentially sensitive.

`wait` polls only commands started with `run`, returns their exit status and
accepts a timeout in seconds. A timeout leaves the command running.
`ratspace close tests` requests closure and ends the run with status 130
when forcibly closed. Ratspace retains the last 32 completed commands'
final screens (up to 64 KiB of text each) and exit statuses in memory.
`mode space --fit` frames the active tab. `mode multiplexer` returns to tiling.

## Session costs

`ratspace cost report --session review --usd 0.125 --input-tokens 500 --output-tokens 80`
replaces the totals for that session in the calling pane. Add `--pane ID`
outside Ratspace. The CLI accepts up to six decimal places and converts to
integer millionths of a US dollar for the wire format.

```json
{"jsonrpc":"2.0","id":1,"method":"cost.report","params":{"id":"pane-1","session":"review","usd_micros":125000,"input_tokens":500,"output_tokens":80}}
```

Include the complete cumulative totals on every report. Omitted token
counts default to zero. `ratspace cost list [--pane ID]` returns the sum in
`usd_micros` and individual `sessions`. The most recently updated 256
pane and session pairs are retained until Ratspace exits, including reports
from closed panes. Poll `cost.list` for updates.

## Native components

Component panes participate in the same list, focus, status and event APIs as
shell panes. Their `component` field identifies the configured executable or
built-in name. The ordered `source_panes` list contains the live links.
`source_pane` is the first source or null. A pane-scoped component closes
when its last source closes. Workspace components survive without sources.
Connect and disconnect take a source ID or label and a destination component
ID. Cycles and removal of the final pane-scoped input are rejected.
`component_ready` indicates a frame is available at the current pane size.

`component.open` accepts a built-in name from `component.list` or an
absolute path to an executable owned by the desktop user. The CLI builds Cargo
projects locally and resolves the executable before making this call. No shell
is involved.
The optional `id` selects the source pane and defaults to the active pane.
`scope` sets the initial data view for components that support it. Accepted values
are `pane` (default) and `workspace`. Launch `picker` to select a built-in
interactively. For `preview`, `file` can specify an absolute path.
Opening the same executable from the same source in the same tab replaces
its process in place. The response includes `id`, `source_pane`, `pid`,
`component` and `reloaded`.

```json
{"jsonrpc":"2.0","id":1,"method":"component.open","params":{"component":"explorer","id":"pane-1"}}
{"jsonrpc":"2.0","id":2,"method":"component.get","params":{"id":"pane-2","text":true}}
```

Raw `component.open` returns after spawn. The CLI additionally checks
`component.get` for a matching PID and `ready: true`. Set `text` to true to
include plain text from the current frame, capped at about 64 KiB. Frame text
is excluded from snapshots and events. See the [agent example](components.md#give-an-agent-a-task).

## Program status

A program can report what it is doing without changing focus, renaming a pane,
or opening the bar. Run this in a Ratspace shell and hold the leader key to see
the tab marker. In Space, look at the right end of the terminal header.

```sh
(
  ratspace status working "Compiling" --app cargo --progress 37
  sleep 3
  ratspace status blocked "Deploy to staging?" --kind permission
  sleep 3
  ratspace status done "Demo complete"
)
```

These commands update the calling pane through `RATSPACE_SOCKET` and
`RATSPACE_PANE`. They are silent on success unless you pass `--json`.
From outside Ratspace or with an explicit `--socket`, specify the target with
`--pane pane-1`. Run `ratspace pane inspect` to see the full `statuses` array
or `ratspace events` to watch for pane updates with `statuses` in `fields`.

| State | Marker | Meaning |
| --- | --- | --- |
| `working` | ● | Running. Space shows a percentage when supplied. |
| `blocked` | ? | Needs input. Optional `--kind` is `permission`, `question`, or `auth`. |
| `error` | ! | Failed |
| `done` | ✓ | Finished |
| `idle` | none | At rest |
| `clear` | none | Remove a record and its children |

The tab shows one marker across all its panes. Blocked work takes priority,
followed by errors, running work and completion. Each Space terminal uses the
same order within its own pane. No graphical window content is covered.
`working` and `blocked` accept an integer `--progress` from 0 to 100.

By default, each report replaces the pane's root record. Use `--id` to track
several tasks independently. Each record inherits `app` from its nearest
ancestor when omitted. Clearing the root removes all records.

```sh
ratspace status working --app ci
ratspace status working --id build/tests --title Tests --progress 58
ratspace status error "Lint failed" --id lint
ratspace status clear --id build
ratspace status clear
```

An ID has up to eight slash-separated segments and at most 128 bytes total.
Each segment and app name uses 1–32 ASCII letters, digits or `_.+-`.
Titles and messages are single-line UTF-8 strings without control characters,
limited to 192 and 2048 bytes respectively. Each pane keeps up to 64 records
in update order and evicts the least recently updated one first.

Programs can also write the [Program Status Protocol (OSC 7501)](https://www.superlogical.com/rex/docs/build/program-status)
directly to their PTY. This works over SSH when the terminal stream passes
through unchanged. Use standard base64 for `msg` and `title` in escape
sequences. The CLI and JSON API take plain text.

```sh
printf '\033]7501;state=working:progress=37:app=cargo:msg=QnVpbGQ=\007'
printf '\033]7501;state=clear\007'
```

Ratspace also accepts OSC 9;4 progress reports until a richer report arrives.
A full terminal reset or `ratspace status clear` restores this fallback.
Shell prompt markers (OSC 133 A) remove working and blocked records. Without
shell integration, programs should clear transient reports on exit. Done and
error records remain until replaced, cleared or reset. Closing the pane drops
all its records. Treat status text as untrusted program output and keep secrets
out of it since other local API clients can see it.

## Socket protocol

Connect to `$RATSPACE_SOCKET` and write a newline-terminated JSON-RPC 2.0
request. Each ordinary connection handles one request and returns one
newline-terminated JSON response. Send one object with a request ID within
five seconds. The 64 KiB limit includes the newline. Batch requests and
notifications from clients are unsupported.

```json
{"jsonrpc":"2.0","id":1,"method":"pane.list","params":{}}
```

The response contains `jsonrpc`, the request `id`, and either `result` or an
`error` object with `code` and `message`. Pass IDs and displayed tab numbers
as strings, for example `{"id":"2"}` in the `params` field of `tab.focus`.
Use IDs exactly as returned. A focus request can fail with `-32000` during
a drag, resize, Space transition, or while another surface holds input.
Retry once the interaction ends.

| Method | Parameters | Result |
| --- | --- | --- |
| `workspace.mode` | `mode` (`space` or `multiplexer`), optional `fit` for Space | Change view |
| `workspace.snapshot` | optional pane `id` | Mode, tabs, panes and apps |
| `tab.list`, `pane.list`, `app.list` | none | Array of matching objects |
| `tab.get`, `pane.get`, `app.get` | optional `id` | One object; defaults to active tab, active pane, or focused app |
| `pane.cwd` | pane `id` | Foreground job or shell directory in `cwd`, or `null` if unavailable or invalid UTF-8 |
| `tab.focus`, `pane.focus`, `app.focus` | `id` | Focuses the item |
| `pane.run` | `argv` array, absolute `cwd`, optional `label` | New pane ID and label |
| `pane.capture` | `id` | Screen text and cursor when available |
| `pane.send` | `id`, either `key` or `text` and/or `submit` | Queue input |
| `pane.wait` | `id` | Nonblocking poll returning `id`, `done` and, on completion, `exit_code` |
| `pane.close` | `id` | Request closure |
| `timeline.list` | optional pane `id` | Recent events newest first, with Unix timestamps |
| `cost.report` | `id`, `session`, `usd_micros`, optional `model`, `input_tokens`, `output_tokens` | Replace session totals |
| `cost.list` | optional pane `id` | Retained session totals |
| `component.list` | none | Built-in names and descriptions |
| `component.open` | `component`, optional `id`, `scope`, `file` | Launch or reload a native pane |
| `component.scope` | component pane `id`, `scope` | Notify the compositor of a scope change |
| `component.connect` / `component.disconnect` | component `id`, `source` | Add or remove one input |
| `component.inputs` | component `id` | Linked panes with cwd and latest published data |
| `component.publish` | component `id`, JSON `data` | Replace output up to 8 KiB |
| `component.snapshot` | component `id` | Workspace filtered to linked panes |
| `component.get` | `id`, optional `text` | Component metadata, readiness and optional rendered text |
| `pane.status` | pane `id`, `status` object | Returns whether the stored records changed |
| `events.subscribe` | none | Initial snapshot, followed by notifications |
| `ping`, `api.list` | none | Version or method list |

Here is a request to update one task. The outer `id` identifies the request,
`params.id` selects the pane and the optional `status.id` selects the record.

```json
{"jsonrpc":"2.0","id":1,"method":"pane.status","params":{"id":"pane-1","status":{"id":"build","state":"working","progress":37,"message":"Compiling"}}}
```

Raw API calls do not inherit shell context. Pass the pane ID explicitly when
needed. A tab includes its `layout` (`split`, `master-stack`, `grid`, or
`scrolling`) and its pane IDs. A pane's `active` field means it is the selected
pane of the active tab. `focused` means its terminal currently receives
keyboard input. Panes include their floating state and `geometry` in multiplexer
terminal cells. Apps report their Wayland `app_id`, title, owning pane when
known, and keyboard focus. An app's `hidden_by_terminal` flag tracks whether
its pane is showing the shell over the app. In Space, panes and apps include
`space` coordinates, size, stacking order (`z`), and selection state. Outside
Space the field is null. Space coordinates are world coordinates in terminal cells.

For `events.subscribe`, keep the read side of the connection open. Its response includes a
`sequence` and complete `workspace` snapshot. Subsequent JSON-RPC
notifications have method `event` and params containing `sequence`, type
`workspace.changed`, a `changes` array, and a replacement `workspace` snapshot.
Each change identifies its `kind` (`workspace`, `tab`, `pane`, or `app`),
`change` (`added`, `removed`, or `updated`), and ID where applicable. Updates
include the names of changed `fields`. For example, a layout change has kind
`tab` and includes `layout` in its fields. Window creation, removal, focus,
title, and space placement are reflected in the same stream. Changes are
coalesced at roughly 50 ms intervals, so intermediate states may not be
observed. Slow or disconnected subscribers are dropped. Reconnect for a new
snapshot. There is no replay across disconnects or Ratspace restarts.

Here is an example of a layout change.

```json
{"kind":"tab","id":"tab-1","change":"updated","fields":["layout"]}
```
