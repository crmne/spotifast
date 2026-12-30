#!/bin/bash
# Add the desktop widgets to Spotifast.app, for every architecture it has.
#
#   packaging/macos/widget/build.sh <app> <team> <entitlements>
#
# bundle.sh runs this before it signs the app with the entitlements written
# here. The app and its sandboxed widgets share a folder that macOS ties to
# the signing team. Needs Xcode, not only its command line tools.
#
# Set CODESIGN_IDENTITY to sign with a Developer ID; the default is an ad-hoc
# signature, for a release that is signed later.
set -euo pipefail

app="$1"
team="$2"
entitlements="$3"
here="$(cd "$(dirname "$0")" && pwd)"

plist="$app/Contents/Info.plist"
read_key() { plutil -extract "$1" raw "$plist"; }
identifier="$(read_key CFBundleIdentifier)"
group="$team.$identifier"
sdk="$(xcrun --sdk macosx --show-sdk-path)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

bridge="$app/Contents/Frameworks/libSpotifastWidgetBridge.dylib"
appex="$app/Contents/PlugIns/SpotifastWidget.appex"
widget="$appex/Contents/MacOS/SpotifastWidget"
mkdir -p "$app/Contents/Frameworks" "$appex/Contents/MacOS" "$appex/Contents/Resources"

# Buttons in a widget are found through metadata that Xcode would otherwise
# extract, from the constant values of types with these protocols.
echo '["AppIntent","AppEntity","AppEnum","EntityQuery","AppShortcutsProvider","AppIntentsPackage","DynamicOptionsProvider"]' \
    > "$work/protocols.json"
bridges=()
widgets=()
for arch in $(lipo -archs "$app/Contents/MacOS/$(read_key CFBundleExecutable)"); do
    xcrun swiftc -swift-version 5 -O -sdk "$sdk" -target "$arch-apple-macos11.0" \
        -parse-as-library -emit-library -module-name SpotifastWidgetBridge \
        -Xlinker -install_name -Xlinker @rpath/libSpotifastWidgetBridge.dylib \
        "$here/Shared.swift" "$here/Bridge.swift" -o "$work/bridge-$arch"
    bridges+=("$work/bridge-$arch")
    xcrun swiftc -swift-version 5 -O -whole-module-optimization -sdk "$sdk" \
        -target "$arch-apple-macos14.0" \
        -parse-as-library -application-extension -module-name SpotifastWidget \
        -Xfrontend -const-gather-protocols-file -Xfrontend "$work/protocols.json" \
        -emit-const-values-path "$work/$arch.swiftconstvalues" \
        -Xlinker -e -Xlinker _NSExtensionMain \
        "$here/Shared.swift" "$here/Widget.swift" -o "$work/widget-$arch"
    widgets+=("$work/widget-$arch")
done
lipo -create "${bridges[@]}" -output "$bridge"
lipo -create "${widgets[@]}" -output "$widget"

# The buttons are the same on every architecture, so the last one's will do.
printf '%s\n' "$here/Shared.swift" "$here/Widget.swift" > "$work/sources"
echo "$work/$arch.swiftconstvalues" > "$work/constvalues"
xcrun appintentsmetadataprocessor --output "$appex/Contents/Resources" \
    --toolchain-dir "$(dirname "$(dirname "$(dirname "$(xcrun --find swiftc)")")")" \
    --module-name SpotifastWidget --sdk-root "$sdk" \
    --xcode-version "$(xcodebuild -version | awk '/Build version/{print $3}')" \
    --platform-family macOS --deployment-target 14.0 --target-triple "$arch-apple-macos14.0" \
    --binary-file "$work/widget-$arch" \
    --source-file-list "$work/sources" --swift-const-vals-list "$work/constvalues" \
    --force > "$work/metadata.log" 2>&1 || { cat "$work/metadata.log" >&2; exit 1; }
for intent in PlayPauseIntent NextIntent PreviousIntent LikeIntent; do
    grep -q "\"$intent\"" "$appex/Contents/Resources/Metadata.appintents/extract.actionsdata" ||
        { echo "the widgets' $intent has no metadata, so its button would do nothing" >&2; exit 1; }
done

cp "$here/Info.plist" "$appex/Contents/Info.plist"
for key in CFBundleShortVersionString CFBundleVersion; do
    plutil -insert $key -string "$(read_key $key)" "$appex/Contents/Info.plist"
done
plutil -insert CFBundleIdentifier -string "$identifier.widget" "$appex/Contents/Info.plist"
for target in "$plist" "$appex/Contents/Info.plist"; do
    plutil -replace SpotifastAppGroup -string "$group" "$target"
done

plutil -create xml1 "$entitlements"
plutil -insert 'com\.apple\.security\.application-groups' -json "[\"$group\"]" "$entitlements"
cp "$entitlements" "$work/widget.entitlements"
plutil -insert 'com\.apple\.security\.app-sandbox' -bool true "$work/widget.entitlements"

sign=(codesign --force --sign "${CODESIGN_IDENTITY:--}")
[ -z "${CODESIGN_IDENTITY:-}" ] || sign+=(--timestamp --options runtime)
"${sign[@]}" "$bridge"
"${sign[@]}" --entitlements "$work/widget.entitlements" "$appex"
