#!/usr/bin/env bash
# Launch the app, screenshot the screen while its window is up, and require
# a clean exit (KUVERT_EXIT_AFTER_MS quits it after the first draw).
#   scripts/smoke-macos.sh <kuvert binary> <png out>
set -euo pipefail

bin=$1
png=$2
mkdir -p "$(dirname "$png")"

# The fictional sample, in memory, no network (KUVERT_SAMPLE is a test-only switch).
KUVERT_SAMPLE=1 KUVERT_EXIT_AFTER_MS=15000 "$bin" &
pid=$!
sleep 8
screencapture -x "$png"
status=0
wait "$pid" || status=$?
echo "kuvert exited with $status"
ls -l "$png"
test "$status" -eq 0
