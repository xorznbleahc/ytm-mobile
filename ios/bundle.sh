#!/bin/sh
# Wraps a built program in an iPhone app folder: bundle.sh <program> <platform> <where>
# <platform> is iPhoneOS or iPhoneSimulator; the app must not be in <where> yet.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
app="$3/YTM Mobile.app"
name=$(echo "$2" | tr '[:upper:]' '[:lower:]')
mkdir -p "$3"
mkdir "$app"
cp "$1" "$app/ytm-mobile"
chmod +x "$app/ytm-mobile"
cp "$here/Info.plist" "$app/Info.plist"
sips -z 120 120 "$here/icon.png" --out "$app/Icon60x60@2x.png" > /dev/null
sips -z 180 180 "$here/icon.png" --out "$app/Icon60x60@3x.png" > /dev/null
plutil -insert CFBundleSupportedPlatforms -json "[\"$2\"]" "$app/Info.plist"
plutil -insert DTPlatformName -string "$name" "$app/Info.plist"
plutil -insert DTSDKName -string "$name$(xcrun --sdk "$name" --show-sdk-version)" "$app/Info.plist"
plutil -convert binary1 "$app/Info.plist"
echo "$app"
