#!/bin/sh
# Runs the app on an iPhone simulator: try.sh <app> <where the pictures go>
# Checks that a song plays, goes on with the app in the background, and that the next one
# starts there by itself. The sound is Apple's public test audio, in the same form as
# YouTube's songs: YouTube gives GitHub's servers none.
set -eu
mkdir -p "$2"
id=dev.ytmmobile.app
audio=https://devstreaming-cdn.apple.com/videos/streaming/examples/bipbop_4x3/gear0
phone=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
all = json.load(sys.stdin)["devices"]
phones = [d["udid"] for runtime in sorted(all) if "iOS" in runtime for d in all[runtime] if d["name"].startswith("iPhone")]
print(phones[-1])')
shot() { xcrun simctl io "$phone" screenshot "$2/$1.png" 2> /dev/null; }

# start <log> <stream>: type a search on the keyboard, press Return and play what's found.
start() {
  SIMCTL_CHILD_YTM_TEST_QUERY="daft punk one more time" SIMCTL_CHILD_YTM_TEST_STREAM="$2" SIMCTL_CHILD_YTM_TEST_OPEN="${3-}" \
    xcrun simctl launch --terminate-running-process --stderr="$1" "$phone" "$id"
}

xcrun simctl bootstatus "$phone" -b > /dev/null
xcrun simctl install "$phone" "$1"
xcrun simctl launch "$phone" "$id"
sleep 8
shot 1-start "$2"

start "$PWD/$2/playlist.txt" "$audio/prog_index.m3u8" 1
sleep 6
shot 1-typing "$2"
sleep 27
shot 2-now-playing "$2"
# Another app in front: this one goes to the background.
xcrun simctl launch "$phone" com.apple.Preferences
sleep 20
xcrun simctl launch "$phone" "$id"
sleep 4
shot 3-back "$2"

# Six seconds of ten, so songs end while in the background. Given a length, a song is
# loaded as YouTube's plain files are.
SIMCTL_CHILD_YTM_TEST_LENGTH=6 start "$PWD/$2/short.txt" "$audio/fileSequence0.aac"
sleep 23
shot 4-list "$2"
xcrun simctl launch "$phone" com.apple.Preferences
sleep 35

# Set for a function, it stays set after it.
unset SIMCTL_CHILD_YTM_TEST_LENGTH

# A music video: its picture upright, then over the whole screen of a phone held sideways,
# and again after a while in the background. Apple's test video shows its own time, to hold
# against the song's.
SIMCTL_CHILD_YTM_TEST_FILM="${audio%0}4/prog_index.m3u8" SIMCTL_CHILD_YTM_TEST_SIDEWAYS=28 start "$PWD/$2/video.txt" "$audio/prog_index.m3u8" 1
sleep 24
shot 6-video "$2"
sleep 6
shot 7-sideways "$2"
xcrun simctl launch "$phone" com.apple.Preferences
sleep 10
xcrun simctl launch "$phone" "$id"
sleep 5
shot 8-video-back "$2"

unset SIMCTL_CHILD_YTM_TEST_FILM SIMCTL_CHILD_YTM_TEST_SIDEWAYS

# YouTube's player script solved by the phone's JavaScript, then Google's sign-in page.
SIMCTL_CHILD_YTM_TEST_SIGN_IN=1 xcrun simctl launch --terminate-running-process --stderr="$PWD/$2/sign-in.txt" "$phone" "$id"
for _ in $(seq 60); do
  sleep 2
  if grep -q "sign-in page shown" "$2/sign-in.txt"; then break; fi
done
sleep 12
shot 5-sign-in "$2"

grep ytm_mobile "$2/playlist.txt" "$2/short.txt" "$2/video.txt" "$2/sign-in.txt" || true
grep -q "keyboard up" "$2/playlist.txt"
grep -q "playing in the background" "$2/playlist.txt"
test "$(grep -c "\(starting\|went on to\) song .* in the background" "$2/short.txt")" -ge 2
grep -q "picture [0-9]*x[0-9]*" "$2/video.txt"
grep -q "playing in the background" "$2/video.txt"
# Still the video, not songs after it.
! grep -q "went on to" "$2/video.txt" || exit 1
grep -q "player solves" "$2/sign-in.txt"
grep -q "sign-in page shown" "$2/sign-in.txt"
