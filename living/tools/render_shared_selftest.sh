#!/usr/bin/env bash
# Known-answer test for render_shared.sh on a scratch lock (docs/TOOLING.md, "Render work and render gates").
# A gate is another process holding the lock exclusively; a pending gate is the .pending file.
set -u
H=$(cd "$(dirname "$0")" && pwd)/render_shared.sh
D=$(mktemp -d); export SLOP_RENDER_LOCK=$D/render.lock; P=$D/render.pending; fail=0
ok() { if [ "$2" -ge "$3" ] && [ "$2" -le "$4" ]; then echo "PASS  $1 (${2} s)"; else echo "FAIL  $1 (${2} s, expected $3-$4)"; fail=1; fi; }
( exec {x}>>"$SLOP_RENDER_LOCK"; flock -x "$x"; sleep 4 ) & sleep 0.5
t=$SECONDS; "$H" true 2>/dev/null; ok "waits while a gate holds the lock" $((SECONDS-t)) 3 5; wait
touch "$P"; ( sleep 12; rm -f "$P" ) & t=$SECONDS; "$H" true 2>/dev/null; ok "waits while a gate is pending" $((SECONDS-t)) 11 22; wait
t=$SECONDS; "$H" true; ok "enters at once when free" $((SECONDS-t)) 0 1
t=$SECONDS; "$H" sleep 3 & "$H" sleep 3 & wait; ok "two shared holders run together" $((SECONDS-t)) 3 4
"$H" sleep 4 & sleep 0.5; t=$SECONDS; ( exec {x}>>"$SLOP_RENDER_LOCK"; flock -x "$x" ) ; ok "a gate waits for in-flight shared work" $((SECONDS-t)) 3 5; wait
"$H" sh -c 'exit 7'; r=$?; [ $r = 7 ] && echo "PASS  the command's exit code (7)" || { echo "FAIL  exit code $r, expected 7"; fail=1; }
rm -rf "$D"; [ $fail = 0 ] && echo "render_shared selftest: all passed" || echo "render_shared selftest: FAILED"; exit $fail
