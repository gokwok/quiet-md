#!/bin/sh
set -eu
work=${1:?Usage: prepare-payload.sh output-directory}
: "${BUILD_NUMBER:?Set BUILD_NUMBER to a positive integer}"
case "$BUILD_NUMBER" in *[!0-9]*|0*) echo "Invalid build number" >&2; exit 2;; esac
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ios=$(cd "$here/.." && pwd)
repo=$(cd "$ios/../.." && pwd)
export CARGO_TARGET_DIR="$repo/target/ios" IPHONEOS_DEPLOYMENT_TARGET=17.0
mkdir -p "$work"
work=$(cd "$work" && pwd)
cd "$repo"
sh "$ios/stage-source.sh"
# Unsplash Access Key 不进仓库：放在 prototypes/ios/unsplash.key（已忽略），构建时编进二进制。
[ ! -f "$ios/unsplash.key" ] || export UNSPLASH_ACCESS_KEY="$(tr -d '[:space:]' < "$ios/unsplash.key")"
cargo build --release --locked --target aarch64-apple-ios --manifest-path "$CARGO_TARGET_DIR/stage/prototypes/ios/Cargo.toml"
cp "$ios/Info.plist" "$work/"
plutil -replace CFBundleExecutable -string '$(EXECUTABLE_NAME)' "$work/Info.plist"
plutil -replace CFBundleVersion -string "$BUILD_NUMBER" "$work/Info.plist"
plutil -remove CFBundleIcons "$work/Info.plist"
for name in AppIcon mo molv dian qie zhe wu xuan; do
    icon="$work/Assets.xcassets/$name.appiconset"
    mkdir -p "$icon"
    source=margin-$name
    [ "$name" != AppIcon ] || source=margin
    rsvg-convert -w 1024 -h 1024 "$ios/icons/$source.svg" -o "$icon/icon.png"
    python3 -c "import sys; from PIL import Image; Image.open(sys.argv[1]).convert('RGB').save(sys.argv[1])" "$icon/icon.png"
    echo '{"images":[{"filename":"icon.png","idiom":"universal","platform":"ios","size":"1024x1024"}],"info":{"author":"xcode","version":1}}' > "$icon/Contents.json"
done
binary="$CARGO_TARGET_DIR/aarch64-apple-ios/release/quiet_md_ios"
cp "$binary" "$work/quiet_md_ios"
