#!/usr/bin/env bash
# render_shared.sh CMD... (installed as ~/.local/share/slop-tools/render-shared): run CMD holding ~/.local/state/slop-build/render.lock SHARED, after any pending or running
# render gate. The dev-box merge queue (run.sh) holds the lock EXCLUSIVELY for each gate-merge and touches
# render.pending while it waits for it, so new shared holders queue behind a waiting gate (no starvation).
# Shared holders run together; a gate waits for in-flight ones to finish (general coordinator, 2026-12-03).
L=${SLOP_RENDER_LOCK:-$HOME/.local/state/slop-build/render.lock}; P=${L%.lock}.pending
[ "$#" -gt 0 ] || { echo "usage: render_shared.sh CMD..." >&2; exit 2; }
w=0; while [ -e "$P" ]; do [ $w = 0 ] && echo "render-shared: a render gate is pending; waiting ($*)" >&2; w=1; sleep 10; done
exec {fd}>>"$L"
if ! flock -s -n "$fd"; then echo "render-shared: a render gate is running; waiting ($*)" >&2; t=$SECONDS; flock -s "$fd"; echo "render-shared: waited $((SECONDS-t)) s" >&2; fi
"$@"
