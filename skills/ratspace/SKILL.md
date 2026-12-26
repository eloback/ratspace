---
name: ratspace
description: Use Ratspace to work on other machines from inside a Ratspace session - build or test a project on a more powerful machine, or start a sub-agent on another machine for a task such as playtesting a game. Use when RATSPACE_SOCKET is set and the task benefits from another machine's CPU, GPU or screen.
---

# Working on other machines through Ratspace

Ratspace is the desktop you run in. It knows a set of machines (`ratspace --json desk machines`), and a *desk* can live on one of them: its terminals run there, and the user can watch them. Use that instead of bare `ssh` for anything long-running, so the user can see what you're doing and the work survives a dropped connection.

Rules:

- **Never switch the user's screen.** Open desks with `--background` and run commands with `--desk`. Never focus desks, panes or apps unless asked.
- **Only touch what you opened.** Don't type into, close or capture desks and panes you didn't create.
- **Work copies go in `/tmp` by default** on the other machine, as `/tmp/<project>-<short-random-id>`. Keep a copy elsewhere (such as under `~/`) only when the user asks for one that persists, and then say where it is.
- **Clean up.** When you're done, close the desks you opened and delete the `/tmp` copies, unless the user wants them kept.
- **No `'` or `\` in commands or directories on another machine.** They're refused, because that machine's login shell may not be POSIX. Use double quotes inside `sh -c "…"`, or put long text in a file.

## Find a machine

```sh
ratspace --json desk machines     # [{"name", "ssh", "ssh_args", "gui"}]
```

`name` is what Ratspace calls it. `ssh` and `ssh_args` reach it directly, for copying files (`ssh <ssh_args> <ssh> …`). Check that it answers before copying anything: `ssh -o BatchMode=yes <ssh> true`.

## Build or test on another machine

1. **Copy the project there**, leaving out build output and dependencies:

   ```sh
   dest=/tmp/myproject-$(head -c4 /dev/urandom | od -An -tx1 | tr -d " \n")
   rsync -az --exclude target --exclude node_modules --exclude result ./ "<ssh>:$dest/"
   ```

   Use the same `$dest` for later syncs, adding `--delete` so files removed here are removed there too.
2. **Open a desk there, in the background**, named so the user knows it's yours. Reuse it for every later command:

   ```sh
   ratspace --json desk open --background --machine <name> --cwd "$dest" --name "agent: myproject build"
   # {"id": "desk-7"}
   ```
3. **Run the command in it.** Give it a unique label, and keep the full log in a file, because `capture` only returns the last screen:

   ```sh
   ratspace --json run --desk desk-7 --label build-1 -- sh -c "cargo build --release > build.log 2>&1; code=\$?; tail -n 40 build.log; exit \$code"
   ```
4. **Wait for it.** `wait` exits with the command's exit code. When the command ends its pane closes, but its output stays readable:

   ```sh
   ratspace wait build-1 --timeout 3600; echo "exit $?"
   ratspace capture -b build-1          # the last screen of output
   ssh <ssh> cat "$dest/build.log"      # the whole log
   ```
5. **Bring artifacts back** if they're needed here: `rsync -az "<ssh>:$dest/target/release/app" ./`.
6. **Clean up:** `ratspace desk close desk-7`, and `ssh <ssh> rm -rf "$dest"` unless the copy should stay.

Nix projects can usually be built remotely without any of this, if the machine is configured as a Nix remote builder (`nix build --builders …`). Prefer that when it's set up.

## Start a sub-agent on another machine

Write the task to a file there, then start the agent in your background desk on that machine, in its own copy of the project:

```sh
ssh <ssh> "cat > $dest/TASK.md" < task.md
ratspace --json run --desk desk-7 --label agent-1 -- sh -c "claude -p --permission-mode auto \"\$(cat TASK.md)\" > REPORT.md 2>&1"
ratspace wait agent-1 --timeout 7200
ssh <ssh> cat "$dest/REPORT.md"
```

The task file should stand on its own:
- what to do;
- where the files are;
- what "done" looks like;
- to write its findings to `REPORT.md` and to clean up after itself.

Start it with your own permission mode, never a looser one: `--dangerously-skip-permissions` only if the user says so. If it fails right away, check `REPORT.md`: Claude may not be signed in on that machine, which the user has to fix. Its status shows in the user's agents panel while it runs.

### When it needs that machine's screen: playtesting

To run a game or an app and look at it, the sub-agent has to work in **that machine's own Ratspace session**, not in your desk. It only can if that machine runs Ratspace on its screen. Start it there over ssh. It then gets an ordinary terminal on that machine, and its windows open on that machine's screen:

Put the agent's command in a script in the copy (`$dest/playtest.sh`, for example `claude -p --permission-mode auto "$(cat TASK.md)" > REPORT.md 2>&1`), then run `ssh <ssh> "ratspace run --label playtest-1 --cwd $dest -- sh playtest.sh"`. Wait and read the report over ssh: `ssh <ssh> ratspace wait playtest-1`, then `ssh <ssh> cat $dest/REPORT.md`.

Tell the playtesting agent, in its task file, how to see and drive the game from its terminal:

- Start the game as a normal command. Its window opens in a pane next to the agent's.
- `grim shot.png` captures the screen; read the image to see the game. `ratspace --json app list` shows the open windows, and `grim -T <capture_id> shot.png` captures one of them by its `capture_id`, also when it is on a tab out of view.
- `wtype` sends keys to the focused window, for example `wtype -k Return` or `wtype -P space -s 500 -p space` (hold space for half a second). Run `ratspace app focus <id>` first to focus the game.
- The user may be using that screen. Keep sessions short, and stop the game when done.

## Useful commands

| Command | What it does |
| --- | --- |
| `ratspace --json desk list` | Desks, their machine and status |
| `ratspace desk open --background --machine M --cwd D --name N` | A desk on M, without switching to it |
| `ratspace run --desk ID --label L [--cwd D] -- CMD…` | Run CMD in a new tab of that desk, on its machine |
| `ratspace wait L [--timeout S]` | Wait for it; exits with its code |
| `ratspace capture -b L` | Its last screen of output |
| `ratspace desk close ID` | Close a desk and its terminals |

Inside a terminal on another machine (`RATSPACE_REMOTE` is set), `ratspace` can't reach the Ratspace showing it. Desk, pane and tab commands refuse to run there, so drive everything from your own terminal.
