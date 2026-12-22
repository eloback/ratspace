# Workspace API and CLI

Ratspace exposes the running desktop through a local Unix socket. Tabs, terminal
panes and Wayland application windows can be listed, inspected and focused.

Start Ratspace as usual. The compositor starts the API automatically and owns
the socket until it exits. Run `ratspace --help` or `ratspace <command> --help`
for the available commands and options.

## CLI

Run these inside a Ratspace terminal or from another shell on the same machine.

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

Each shell started by Ratspace receives `RATSPACE_SOCKET` and `RATSPACE_PANE`.
An explicit `--socket PATH` takes precedence over `RATSPACE_SOCKET`. Without
either, the CLI discovers a running instance in `$XDG_RUNTIME_DIR` (or `/tmp`
if the runtime path is unavailable, non-UTF-8, or too long for a Unix socket).
If several are running, select one explicitly. The socket's parent directory
is private (0700) and the socket is owner-only (0600). Processes running as
the same user can access the API and its focus actions.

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
| `workspace.snapshot` | none | Mode, tabs, panes and apps |
| `tab.list`, `pane.list`, `app.list` | none | Array of matching objects |
| `tab.get`, `pane.get`, `app.get` | optional `id` | One object; defaults to active tab, active pane, or focused app |
| `tab.focus`, `pane.focus`, `app.focus` | `id` | Focuses the item |
| `events.subscribe` | none | Initial snapshot, followed by notifications |
| `ping`, `api.list` | none | Version or method list |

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
