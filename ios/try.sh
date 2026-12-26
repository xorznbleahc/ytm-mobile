#!/bin/sh
# Runs the app on an iPhone simulator, has it search and play a song, and checks that the
# song still plays with the app in the background: try.sh <app> <where the pictures go>
set -eu
mkdir -p "$2"
id=dev.ytmmobile.app
phone=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
all = json.load(sys.stdin)["devices"]
phones = [d["udid"] for runtime in sorted(all) if "iOS" in runtime for d in all[runtime] if d["name"].startswith("iPhone")]
print(phones[-1])')
xcrun simctl bootstatus "$phone" -b
xcrun simctl install "$phone" "$1"
# Shows the empty screen first.
xcrun simctl launch "$phone" "$id"
sleep 8
xcrun simctl io "$phone" screenshot "$2/1-start.png"

SIMCTL_CHILD_YTM_TEST_QUERY="daft punk one more time" SIMCTL_CHILD_RUST_BACKTRACE=1 \
  xcrun simctl launch --terminate-running-process --stdout="$PWD/$2/out.txt" --stderr="$PWD/$2/log.txt" "$phone" "$id"
sleep 25
xcrun simctl io "$phone" screenshot "$2/2-playing.png"
# Another app in front: this one goes to the background.
xcrun simctl launch "$phone" com.apple.Preferences
sleep 15
xcrun simctl io "$phone" screenshot "$2/3-background.png"
xcrun simctl launch "$phone" "$id"
sleep 4
xcrun simctl io "$phone" screenshot "$2/4-back.png"

SIMCTL_CHILD_YTM_TEST_QUERY="daft punk one more time" SIMCTL_CHILD_YTM_TEST_OPEN=1 \
  xcrun simctl launch --terminate-running-process "$phone" "$id"
sleep 20
xcrun simctl io "$phone" screenshot "$2/5-now-playing.png"

cat "$2/log.txt"
grep -q "playing in the background" "$2/log.txt"
