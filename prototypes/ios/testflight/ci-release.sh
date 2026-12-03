#!/usr/bin/env bash
set -euo pipefail

: "${TEAM_ID:?Set the Apple Developer team ID}"
: "${BUILD_NUMBER:?Set a new build number}"
: "${IOS_DISTRIBUTION_P12_BASE64:?Set the Base64-encoded Apple Distribution identity}"
: "${IOS_DISTRIBUTION_P12_PASSWORD:?Set the Apple Distribution identity password}"
: "${IOS_APP_STORE_PROFILE_BASE64:?Set the Base64-encoded App Store profile}"

upload=${UPLOAD_TO_TESTFLIGHT:-false}
case "$upload" in
    true)
        : "${ASC_KEY_ID:?Set the App Store Connect key ID}"
        : "${ASC_ISSUER_ID:?Set the App Store Connect issuer ID}"
        : "${ASC_PRIVATE_KEY:?Set the App Store Connect private key}"
        : "${IOS_ARCHIVE_AGE_RECIPIENT:?Set an age public recipient for the release archive}"
        ;;
    false) ;;
    *) echo "Invalid UPLOAD_TO_TESTFLIGHT value" >&2; exit 2 ;;
esac

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
umask 077
work=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/quiet-ios-release.XXXXXX")
keychain="$work/release.keychain-db"
installed_profile=
cleanup() {
    security delete-keychain "$keychain" >/dev/null 2>&1 || true
    if [[ -n "$installed_profile" ]]; then rm -f "$installed_profile"; fi
    rm -rf "$work"
}
trap cleanup EXIT

printf '%s' "$IOS_DISTRIBUTION_P12_BASE64" | base64 -D > "$work/identity.p12"
printf '%s' "$IOS_APP_STORE_PROFILE_BASE64" | base64 -D > "$work/app-store.mobileprovision"
if [[ "$upload" == true ]]; then
    printf '%s\n' "$ASC_PRIVATE_KEY" > "$work/AuthKey.p8"
fi
unset IOS_DISTRIBUTION_P12_BASE64 IOS_APP_STORE_PROFILE_BASE64 ASC_PRIVATE_KEY

password=$(openssl rand -hex 32)
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$work/identity.p12" -k "$keychain" -P "$IOS_DISTRIBUTION_P12_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" "$HOME/Library/Keychains/login.keychain-db"
unset IOS_DISTRIBUTION_P12_PASSWORD
rm -f "$work/identity.p12"

bundle=com.s1dashu.quietmd.prototype
security cms -D -i "$work/app-store.mobileprovision" > "$work/profile.plist"
python3 - "$work/profile.plist" "$TEAM_ID" "$bundle" <<'PY'
import datetime
import plistlib
import sys

path, team, bundle = sys.argv[1:]
with open(path, "rb") as stream:
    profile = plistlib.load(stream)
entitlements = profile["Entitlements"]
icloud = entitlements.get("com.apple.developer.icloud-container-environment", [])
if isinstance(icloud, str):
    icloud = [icloud]
if (
    team not in profile["TeamIdentifier"]
    or entitlements.get("application-identifier") != f"{team}.{bundle}"
    or entitlements.get("get-task-allow", False)
    or profile.get("ProvisionsAllDevices", False)
    or "ProvisionedDevices" in profile
    or "Production" not in icloud
    or profile["ExpirationDate"].replace(tzinfo=datetime.timezone.utc) <= datetime.datetime.now(datetime.timezone.utc)
):
    sys.exit("Use a valid App Store distribution profile for this team, bundle ID and Production iCloud.")
PY
profile_id=$(/usr/libexec/PlistBuddy -c 'Print :UUID' "$work/profile.plist")
if [[ ! "$profile_id" =~ ^[[:xdigit:]]{8}(-[[:xdigit:]]{4}){3}-[[:xdigit:]]{12}$ ]]; then
    echo "Invalid distribution profile UUID" >&2
    exit 1
fi
profile_dir="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"
mkdir -p "$profile_dir"
[[ ! -e "$profile_dir/$profile_id.mobileprovision" ]]
cp "$work/app-store.mobileprovision" "$profile_dir/$profile_id.mobileprovision"
installed_profile="$profile_dir/$profile_id.mobileprovision"

DISTRIBUTION_PROFILE="$profile_id" "$here/archive.sh"
archive="$repo/target/ios/testflight/Quiet-$BUILD_NUMBER.xcarchive"
python3 - "$work/ExportOptions.plist" "$TEAM_ID" "$bundle" "$profile_id" <<'PY'
import plistlib
import sys

path, team, bundle, profile_id = sys.argv[1:]
with open(path, "wb") as stream:
    plistlib.dump({
        "method": "app-store-connect",
        "destination": "export",
        "signingStyle": "manual",
        "signingCertificate": "Apple Distribution",
        "teamID": team,
        "provisioningProfiles": {bundle: profile_id},
        "iCloudContainerEnvironment": "Production",
        "uploadSymbols": True,
        "testFlightInternalTestingOnly": True,
        "manageAppVersionAndBuildNumber": False,
    }, stream)
PY
xcodebuild -exportArchive -archivePath "$archive" -exportPath "$work/export" \
    -exportOptionsPlist "$work/ExportOptions.plist"

ipas=("$work/export/"*.ipa)
[[ "${#ipas[@]}" == 1 && -s "${ipas[0]}" ]]
ditto -x -k "${ipas[0]}" "$work/unpacked"
app="$work/unpacked/Payload/Quiet.app"
codesign --verify --strict "$app"
codesign -dv --verbose=4 "$app" 2> "$work/signature.txt"
grep -q '^Authority=Apple Distribution:' "$work/signature.txt"
codesign -d --entitlements - --xml "$app" > "$work/entitlements.plist"
python3 - "$app/Info.plist" "$work/entitlements.plist" "$TEAM_ID" "$bundle" "$BUILD_NUMBER" <<'PY'
import plistlib
import sys

info_path, entitlements_path, team, bundle, build = sys.argv[1:]
with open(info_path, "rb") as stream:
    info = plistlib.load(stream)
with open(entitlements_path, "rb") as stream:
    entitlements = plistlib.load(stream)
if (
    info["CFBundleIdentifier"] != bundle
    or info["CFBundleVersion"] != build
    or entitlements.get("application-identifier") != f"{team}.{bundle}"
    or entitlements.get("get-task-allow", False)
    or entitlements.get("com.apple.developer.icloud-container-environment") != "Production"
    or "iCloud.com.s1dashu.quietmd" not in entitlements.get("com.apple.developer.icloud-container-identifiers", [])
):
    sys.exit("Distribution IPA failed bundle, build number, team or iCloud validation.")
PY
sh "$here/verify-symbols.sh" "$archive"
echo "Verified App Store distribution export for $bundle, build $BUILD_NUMBER."

if [[ "$upload" == true ]]; then
    encrypted_archive="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/Quiet-$BUILD_NUMBER.xcarchive.tar.age"
    tar -C "$(dirname "$archive")" -cf - "$(basename "$archive")" |
        age -r "$IOS_ARCHIVE_AGE_RECIPIENT" -o "$work/archive.tar.age"
    mv "$work/archive.tar.age" "$encrypted_archive"
    plutil -replace destination -string upload "$work/ExportOptions.plist"
    xcodebuild -exportArchive -archivePath "$archive" -exportPath "$work/upload" \
        -exportOptionsPlist "$work/ExportOptions.plist" -allowProvisioningUpdates \
        -authenticationKeyPath "$work/AuthKey.p8" \
        -authenticationKeyID "$ASC_KEY_ID" -authenticationKeyIssuerID "$ASC_ISSUER_ID"
    echo "Upload completed. Check App Store Connect for processing and internal group assignment."
fi
