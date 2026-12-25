# Web app

`ratspace web` serves a small web app for phones: your desks, the agents
and their status (filterable like the [agents panel](agents.md)), the screen
of any terminal, and a box and keys to type into it, so you can answer an
agent away from the desk. Picking **Focus** or **Show** shows that pane or
desk on the desktop.

It is off by default. It is a separate process that Ratspace starts and
stops (and starts again if it ends), and that talks to it over its API
socket. Up to four pages can be open at once.

```toml
[web]
enabled = true
listen = "127.0.0.1:7681"   # one address; never all interfaces
```

## Reaching it from a phone

The app listens on one address you choose. It refuses `0.0.0.0` and
`[::]`, because it controls your terminals. Two setups work well on a
private network such as [Tailscale](https://tailscale.com):

- **HTTPS through `tailscale serve`** (recommended): keep the default
  loopback address and run `tailscale serve --bg 7681`. The app is then at
  `https://<machine>.<tailnet>.ts.net`, only inside your tailnet. HTTPS also
  lets the page show notifications.
- **The machine's Tailscale address**, such as `listen = "100.64.0.10:7681"`.
  This is plain HTTP inside the tailnet.

## Pairing

Every request needs a device session. Print a pairing link and open it on
the phone:

```sh
ratspace web url                                     # for [web] listen
ratspace web url --base https://desktop.example.ts.net
```

The link works once, within ten minutes. It sets a cookie for that device
(`HttpOnly`, `SameSite=Strict`, valid for a year) and goes to the app.
Scripts can pair with `curl` the same way and send the session as
`Authorization: Bearer <session>`. `ratspace web revoke` unpairs every
device at once. Sessions are kept in `$XDG_STATE_HOME/ratspace/web-sessions`.

A paired device is as powerful as a shell: it can type into any terminal,
including those on other machines. The app can't call other API methods
(only reading the workspace and screens, typing into panes, and focusing
panes and desks), but typing is enough to run anything. Keep it on a private
network. It warns when `listen` is neither loopback nor a Tailscale
address. Over plain HTTP on loopback, other web services on the same machine
see the cookie too, so prefer `tailscale serve`, which also marks it
`Secure`.

## Notifications

While the page is open in the background (such as in another tab), it
notifies when an agent needs you, is done or failed. Tap **Notify me** once
to allow it. Browsers allow this only over HTTPS, as with
`tailscale serve`. Closed pages don't get notifications yet.
