# Web app

`ratspace web` serves a small web app for phones: your desks, the agents
and their status (filterable like the [agents panel](agents.md)), the screen
of any terminal, and a box and keys to type into it, so you can answer an
agent away from the desk. Picking **Focus** or **Show** shows that pane or
desk on the desktop.

It is off by default. It is a separate process that Ratspace starts and
stops, and that talks to it over its API socket.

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

Every request needs a token, which is made on first use and kept in
`$XDG_STATE_HOME/ratspace/web-token`. Print the pairing link and open it
once on the phone:

```sh
ratspace web url --base https://desktop.example.ts.net
```

The link sets a cookie (`HttpOnly`, `SameSite=Strict`, valid for a year)
and goes to the app. Scripts can send `Authorization: Bearer <token>`
instead. `ratspace web revoke` makes a new token, which unpairs every device.

The app can only read the workspace and screens, type into panes, and focus
panes and desks. It can't start programs or run any other API method.

## Notifications

While the page is open in the background (such as in another tab), it
notifies when an agent needs you, is done or failed. Tap **Notify me** once
to allow it. Browsers allow this only over HTTPS, as with
`tailscale serve`. Closed pages don't get notifications yet.
