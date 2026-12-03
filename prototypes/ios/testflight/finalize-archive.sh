#!/bin/sh
set -eu
archive=${1:?Usage: finalize-archive.sh path/to/Quiet.xcarchive}
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
binary="$repo/target/ios/aarch64-apple-ios/release/quiet_md_ios"
app="$archive/Products/Applications/Quiet.app"
codesign --verify --strict "$app"
# 确认归档里打包了本次 Release 的可执行文件。签名和 strip 会改变文件哈希，但保留 Mach-O UUID。
[ "$(xcrun dwarfdump --uuid "$binary" | cut -d ' ' -f 2)" = "$(xcrun dwarfdump --uuid "$app/quiet_md_ios" | cut -d ' ' -f 2)" ]
mkdir -p "$archive/dSYMs"
dsym="$archive/dSYMs/Quiet.app.dSYM"
ditto "$binary.dSYM/" "$dsym"
# Cargo 在 DWARF 文件名末尾加了哈希；Xcode 用包内可执行文件名查找符号。
set -- "$dsym"/Contents/Resources/DWARF/quiet_md_ios-*
mv "$1" "$dsym/Contents/Resources/DWARF/quiet_md_ios"
relocations="$dsym/Contents/Resources/Relocations/aarch64"
if [ -f "$relocations/${1##*/}.yml" ]; then mv "$relocations/${1##*/}.yml" "$relocations/quiet_md_ios.yml"; fi
sh "$here/verify-symbols.sh" "$archive"
