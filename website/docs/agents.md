# Agents

Ratspace knows what the programs in your panes are doing when they tell it:
working, waiting for you (blocked), done, failed or idle. Coding agents are the
main use. With several running across desks and machines, you hear when one
needs you, you see which desk it is on, and you can jump to it.

## Status

A program reports status with `ratspace status` or the OSC 7501 sequence (see
the [API reference](protocol.md)). Status from panes on other machines passes
through their host daemon.

Agents that have hooks don't need any of that: `ratspace hook` reads their
hook events.

- **Claude Code**: add `ratspace hook claude` as the command of the
  `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `Notification`, `Stop`
  and `SessionEnd` hooks:

  ```json
  {
    "hooks": {
      "Notification": [{ "hooks": [{ "type": "command", "command": "ratspace hook claude" }] }],
      "Stop": [{ "hooks": [{ "type": "command", "command": "ratspace hook claude" }] }]
    }
  }
  ```

  and the same for the other events. `SessionStart` also sets the pane's
  restore command to `claude --resume <session>`, so a restored session (see
  [Sessions](sessions.md)) brings the conversation back.

- **Codex**: set `notify = ["ratspace", "hook", "codex"]` in its config. Codex
  reports finished turns.

The hook never fails the agent. Outside Ratspace it does nothing.

## Notifications

When a pane's status becomes blocked, done or error, Ratspace shows a desktop
notification with the agent's name, its message and the desk. Choosing the
notification's **Focus** action switches to that desk and focuses the pane.
There is no notification for the pane you are looking at.

```toml
[notifications]
enabled = true
command = ["notify-send", "--app-name=Ratspace", "--action=focus=Focus", "--wait"]
states = ["blocked", "done", "error"]
focused = false
```

`command` gets the title and body as its last two arguments. If it prints
`focus`, the pane is focused, which is what `notify-send --action=focus=…
--wait` does.

While another desk needs attention, the bar's desk chip shows `?` (an agent
waits for you), `!` (one failed) or `✓` (one finished). The desk switcher
shows the same marks for each desk.

## The agents panel

The `agents` component (leader+g) lists every agent on every desk and machine,
most urgent first: panes that report status, and panes running a known agent.
Type to search by name, desk, machine or message. Tab cycles the status filter
(all, needs you, working, done, failed, idle). Enter goes to the agent's pane,
switching desk if needed.
