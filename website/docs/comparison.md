# Comparison

Ratspace is both a terminal multiplexer and a Wayland desktop for Linux.

## Terminal workspaces

| Tool | What runs in a pane? | Can I reattach? |
| --- | --- | --- |
| Ratspace | A terminal, a Wayland app or a [Ratatui component](components.md) | No. Quitting ends the session. |
| [Rex](https://www.superlogical.com/rex/docs/what-is-rex) | A terminal block on a Rex server | Yes, even over SSH or Tailscale. |
| [Zellij](https://zellij.dev/documentation/cli-actions.html#detach) | A terminal or a [Wasm plugin](https://zellij.dev/documentation/plugins.html) | Yes, from a terminal or [browser](https://zellij.dev/documentation/web-client.html). |
| [tmux](https://github.com/tmux/tmux/wiki/Getting-Started#attaching-and-detaching) | A terminal | Yes, with `tmux attach` on the host. |

## Wayland desktops

| Desktop | Run `firefox` in a shell | Layout |
| --- | --- | --- |
| [Ratspace](./#try-it-out) | Switch between Firefox and its shell in one pane. | Tile panes or drag them around in Space. |
| [Sway](https://swaywm.org/) | Firefox opens in a separate window. | Split, stack or tab windows. |
| [niri](https://github.com/niri-wm/niri) | Firefox opens in a new column by default. | Scroll sideways through columns. |
