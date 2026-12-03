#!/bin/sh
set -eu
printf 'Xcode Cloud post-build: action=%s exit=%s\n' "${CI_XCODEBUILD_ACTION:-unset}" "${CI_XCODEBUILD_EXIT_CODE:-unset}"
if [ "${CI_XCODEBUILD_EXIT_CODE:-0}" != 0 ]; then
    echo 'Archive verification skipped because xcodebuild failed.'
    exit 0
fi
if [ -z "${CI_ARCHIVE_PATH:-}" ]; then
    case "${CI_XCODEBUILD_ACTION:-}" in
        analyze|build|build-for-testing|test|test-without-building)
            echo 'No archive to verify for this action.'
            exit 0
            ;;
    esac
fi
: "${CI_ARCHIVE_PATH:?Xcode Cloud did not provide the archive path}"
here=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
codesign --verify --strict "$CI_ARCHIVE_PATH/Products/Applications/Quiet.app"
echo 'Archive app signature verified.'
sh "$here/verify-symbols.sh" "$CI_ARCHIVE_PATH"
