#!/bin/sh
set -eu
[ "${CI_XCODEBUILD_ACTION:-}" = archive ] || exit 0
[ "${CI_XCODEBUILD_EXIT_CODE:-0}" = 0 ] || exit 0
: "${CI_ARCHIVE_PATH:?Xcode Cloud did not provide the archive path}"
here=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
sh "$here/finalize-archive.sh" "$CI_ARCHIVE_PATH"
