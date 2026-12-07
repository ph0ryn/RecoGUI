#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../.."

version=$(awk '
  /^[[:space:]]*\[workspace\.package\][[:space:]]*(#.*)?$/ { in_package = 1; next }
  /^[[:space:]]*\[/ { in_package = 0 }
  in_package && /^[[:space:]]*version[[:space:]]*=[[:space:]]*"/ {
    split($0, fields, "\"")
    print fields[2]
    exit
  }
' Cargo.toml)
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Expected a numeric major.minor.patch version in [workspace.package]" >&2
  exit 1
fi

case "$#:${1:-}" in
  0:) app_only=false ;;
  1:--app-only) app_only=true ;;
  1:--version) printf '%s\n' "$version"; exit 0 ;;
  *) echo "Usage: $0 [--app-only | --version]" >&2; exit 2 ;;
esac

export CARGO_TARGET_DIR="$PWD/target"
target=aarch64-apple-darwin
release_dir="$CARGO_TARGET_DIR/$target/release"
app_path="$release_dir/bundle/macos/RecoGUI.app"
dmg_path="$release_dir/bundle/dmg/RecoGUI_${version}_aarch64.dmg"

cargo build --locked --release -p reco-gui --target "$target"
cargo build --locked --release -p reco-cli --target "$target"

rm -rf -- "$app_path"
contents="$app_path/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources/vad"
cp "$release_dir/reco-gui" "$release_dir/reco-cli" "$contents/MacOS/"
cp assets/icons/icon.icns "$contents/Resources/"
cp assets/vad/silero_vad.onnx assets/vad/LICENSE "$contents/Resources/vad/"

cat > "$contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.ph0ryn.recogui</string>
  <key>CFBundleName</key>
  <string>RecoGUI</string>
  <key>CFBundleDisplayName</key>
  <string>RecoGUI</string>
  <key>CFBundleExecutable</key>
  <string>reco-gui</string>
  <key>CFBundleVersion</key>
  <string>$version</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>LSMinimumSystemVersion</key>
  <string>15.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSMicrophoneUsageDescription</key>
  <string>音声を文字起こしするためにマイクを使用します。</string>
  <key>NSAudioCaptureUsageDescription</key>
  <string>デスクトップ音声を文字起こしするためにシステムの音声を使用します。</string>
</dict>
</plist>
EOF

# Sign the app before creating the distribution image.
codesign --force --deep --sign - "$app_path"
codesign --verify --deep --strict "$app_path"
printf 'Built and verified %s\n' "$app_path"

if [[ $app_only == true ]]; then
  exit 0
fi

stage_dir=$(mktemp -d)
trap 'rm -rf "$stage_dir"' EXIT
ditto "$app_path" "$stage_dir/RecoGUI.app"
ln -s /Applications "$stage_dir/Applications"
mkdir -p "$release_dir/bundle/dmg"
hdiutil create -ov -volname RecoGUI -srcfolder "$stage_dir" -format UDZO "$dmg_path"
