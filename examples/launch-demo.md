# Flight deck

Record one terminal driving two live components. Run this from the checkout
in a running Ratspace session with Bash, Git and GNU sed. A wide window with
at least 80 columns and 26 rows leaves room for the whole checklist.

```sh
bash examples/launch-demo.sh
```

The script creates a temporary Git repository, prints its path and opens a
tab labeled `flight-deck`. The simulated release writes a real Markdown
checklist and sends program reports. It makes no network requests.

1. Start recording before running the script. Let the panes split, then let
   Space frame the group. Hold for a beat on the two arrows.
2. Type **y** and press **Enter** at the launch prompt. Within two seconds
   the blocked task turns green and Preview checks off the last item.
3. Press **Enter** again to close the terminal. The linked panes shrink away
   together. End the clip there.

To drive the same scene from a second shell, use the commands below. Allow
time for the view transition and the component refresh between shots.

```sh
bash examples/launch-demo.sh approve
ratspace capture -b flight-deck
bash examples/launch-demo.sh stop
```

For a longer take, use **Alt+C** from the terminal to open Processes before
approval. Run `ratspace mode space --fit` to reframe. Switch Processes to
Workspace with **Tab** to keep it open after the terminal closes.

The temporary checkout remains available for retakes. Each run creates a
fresh directory. Close the previous demo before reusing its label.
