#!/usr/bin/env bash
# Builds dist/kuvert.app (ad-hoc signed) and out/kuvert-<tag>-macos-arm64.dmg
# with the app next to an /Applications link.
#   scripts/package-macos.sh v0.1.0
set -euo pipefail

tag=$1
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
app=dist/kuvert.app
dmg=out/kuvert-$tag-macos-arm64.dmg

cargo build --release --locked -p kuvert-app
cargo about generate --locked --fail -c packaging/about.toml packaging/about.hbs \
  -o target/THIRD_PARTY_NOTICES.txt

rm -rf dist
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" out
cp target/release/kuvert "$app/Contents/MacOS/kuvert"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp target/THIRD_PARTY_NOTICES.txt "$app/Contents/Resources/THIRD_PARTY_NOTICES.txt"
cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key>
	<string>kuvert</string>
	<key>CFBundleDisplayName</key>
	<string>kuvert</string>
	<key>CFBundleIdentifier</key>
	<string>dev.kuvert.app</string>
	<key>CFBundleExecutable</key>
	<string>kuvert</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$version</string>
	<key>CFBundleVersion</key>
	<string>$version</string>
	<key>CFBundleDevelopmentRegion</key>
	<string>ja</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.productivity</string>
	<key>NSHighResolutionCapable</key>
	<true/>
</dict>
</plist>
EOF
plutil -lint "$app/Contents/Info.plist"

# Apple Silicon refuses to launch unsigned bundles; ad-hoc signing is enough.
codesign --force --sign - "$app"
codesign --verify --strict --verbose=2 "$app"

stage=$(mktemp -d)
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dmg"
hdiutil create -volname kuvert -srcfolder "$stage" -ov -format UDZO "$dmg"

# Prove the image mounts and holds a valid app.
mnt=$(mktemp -d)
hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$dmg"
ls -la "$mnt"
codesign --verify --strict "$mnt/kuvert.app"
hdiutil detach "$mnt"
ls -l "$dmg"
