#!/usr/bin/env bash
# Run inside Ratspace, or from a shell that can discover its socket.
set -euo pipefail
rs() { "${RATSPACE_BIN:-ratspace}" "$@"; }
label=flight-deck

case ${1:-stage} in
  approve) rs send -b "$label" --submit y; exit ;;
  stop) rs close "$label"; exit ;;
  stage) ;;
  *) echo "Usage: $0 [stage|approve|stop]" >&2; exit 2 ;;
esac

rs ping >/dev/null
rs mode multiplexer
sleep .4
project=$(mktemp -d "${TMPDIR:-/tmp}/ratspace-demo.XXXXXXXX")
printf 'Demo project in %s\n' "$project"
cd "$project"
git init -q -b main
mkdir -p src reports
printf 'fn main() { println!("Ready for launch"); }\n' >src/main.rs
printf '# Flight deck\n' > README.md
git add README.md src/main.rs
git -c user.name=Flight -c user.email=flight@example.invalid -c commit.gpgsign=false commit -qm 'Initial flight plan'
cat >flight.sh <<'FLIGHT'
set -eu
rs() { "$RATSPACE_BIN" "$@"; }
report() { rs status "$1" "$2" --id "$3" --title "$4" "${@:5}"; }
printf '\033[1;36m  ✦  FLIGHT DECK\033[0m\n\n'
report done '12 checks passed' tests Tests
printf '  \033[32m✓\033[0m  Telemetry online\n'
report working 'Preparing release' build Build --progress 75
printf '  \033[32m✓\033[0m  Compiled flight plan\n'
cat >README.md <<'PLAN'
# Flight plan

- [x] Check telemetry
- [x] Compile flight plan
- [ ] Approve launch

## Destination
Low Earth orbit
PLAN
report blocked 'Approve launch?' gate Launch --kind permission
printf '\n  Approve launch? [y/N] '
read -r answer
if [[ $answer == y ]]; then
    printf '  \033[1;32mLiftoff!\033[0m\n'
    sed -i 's/\[ \] Approve launch/[x] Approve launch/' README.md
    printf '\n## Status\nIn orbit. All systems nominal.\n' >>README.md
    report done 'Released to orbit' build Build
    report done 'Approved' gate Launch
    printf '{"state":"in orbit"}\n' >reports/flight.json
else
    report idle 'Standing by' gate Launch
fi
printf '  Press Enter to close the demo.'
read -r
FLIGHT

rs run --label "$label" --cwd "$project" -- bash flight.sh
sleep .5
rs component run activity --pane "$label"
rs component run preview --pane "$label" --file "$project/README.md"
rs pane focus "$label" >/dev/null
rs mode space --fit
