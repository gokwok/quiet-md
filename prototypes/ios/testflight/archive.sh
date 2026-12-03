#!/bin/sh
# 本地默认使用开发身份，CI 可以直接用分发身份归档。
set -eu
: "${TEAM_ID:?Set TEAM_ID to your Apple Developer team ID}"
: "${BUILD_NUMBER:?Set BUILD_NUMBER to a new positive integer}"
case "$BUILD_NUMBER" in *[!0-9]*|0*) echo "Invalid build number" >&2; exit 2;; esac
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ios=$(cd "$here/.." && pwd)
repo=$(cd "$ios/../.." && pwd)
export CARGO_TARGET_DIR="$repo/target/ios" IPHONEOS_DEPLOYMENT_TARGET=17.0
output="$CARGO_TARGET_DIR/testflight"
archive="$output/Quiet-$BUILD_NUMBER.xcarchive"
mkdir -p "$output"
[ ! -e "$archive" ] || { echo "Archive already exists: $archive" >&2; exit 1; }
work=$(mktemp -d "${TMPDIR:-/tmp}/quiet-archive.XXXXXX")
trap 'rm -rf "$work"' EXIT
sh "$here/prepare-payload.sh" "$work"
cp "$here/project.yml" "$ios/QuietMd.entitlements" "$work/"
cd "$work"
xcodegen generate
set -- DEVELOPMENT_TEAM="$TEAM_ID"
if [ -n "${DISTRIBUTION_PROFILE:-}" ]; then
    set -- "$@" CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="Apple Distribution" PROVISIONING_PROFILE_SPECIFIER="$DISTRIBUTION_PROFILE"
elif [ -n "${DEVELOPMENT_PROFILE:-}" ]; then
    set -- "$@" CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="Apple Development" PROVISIONING_PROFILE_SPECIFIER="$DEVELOPMENT_PROFILE"
fi
xcodebuild -project Quiet.xcodeproj -scheme Quiet -configuration Release -destination 'generic/platform=iOS' \
    -archivePath "$work/Quiet.xcarchive" -derivedDataPath "$work/derived" "$@" archive
sh "$here/finalize-archive.sh" "$work/Quiet.xcarchive"
mv "$work/Quiet.xcarchive" "$archive"
echo "$archive"
