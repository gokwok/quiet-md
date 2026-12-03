#!/bin/sh
set -eu
[ "${CI_XCODEBUILD_ACTION:-}" = archive ] || exit 0
: "${CI_BUILD_NUMBER:?Xcode Cloud did not assign a build number}"
here=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
repo=$(cd "$here/../../.." && pwd)
cd "$repo"

[ "$(uname -m)" = arm64 ] || { echo "The iOS archive requires Apple Silicon." >&2; exit 1; }
[ "$(sw_vers -productVersion | cut -d . -f 1)" -ge 26 ] || { echo "Choose macOS 26 or later for this workflow." >&2; exit 1; }
if ! command -v rustup >/dev/null 2>&1 && [ ! -x "$HOME/.cargo/bin/rustup" ]; then
    installer=$(mktemp)
    trap 'rm -f "$installer"' EXIT
    curl -fsSL https://sh.rustup.rs -o "$installer"
    sh "$installer" -y --no-modify-path --default-toolchain none
fi
export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rsvg-convert >/dev/null 2>&1; then brew install librsvg; fi
python3 -m venv "$repo/target/ios/xcode-cloud-venv"
export PATH="$repo/target/ios/xcode-cloud-venv/bin:$PATH"
python3 -m pip install Pillow
BUILD_NUMBER="$CI_BUILD_NUMBER" sh "$here/prepare-payload.sh" "$repo/target/ios/xcode-cloud"
