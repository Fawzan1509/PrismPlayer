#!/usr/bin/env bash
set -euo pipefail

# Packages PrismPlayer.app (SwiftUI frontend + embedded Rust remux proxy)
# into a drag-to-Applications macOS disk image: dist/PrismPlayer.dmg

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

APP_NAME="PrismPlayer"
VERSION="${VERSION:-0.2.0}"
BUNDLE_ID="com.prismplayer.macos"

DIST_DIR="${REPO_ROOT}/dist"
STAGE_DIR="${DIST_DIR}/dmg-stage"
APP_BUNDLE="${DIST_DIR}/${APP_NAME}.app"
DMG_PATH="${DIST_DIR}/${APP_NAME}.dmg"
ZIP_PATH="${DIST_DIR}/${APP_NAME}-${VERSION}.zip"

MACOS_BIN="${REPO_ROOT}/macos/.build/release/MkvPlayer"
PROXY_BIN="${REPO_ROOT}/proxy/target/release/mkv-remux-proxy"

echo "==> Checking release binaries..."
if [[ ! -x "$PROXY_BIN" ]]; then
  echo "Building Rust proxy (release)..."
  (cd "${REPO_ROOT}/proxy" && cargo build --release --offline)
fi
if [[ ! -x "$MACOS_BIN" ]]; then
  echo "Building SwiftUI app (release)..."
  swift build -c release --package-path "${REPO_ROOT}/macos"
fi

echo "==> Preparing dist directory..."
rm -rf "$APP_BUNDLE" "$STAGE_DIR" "$DMG_PATH" "$ZIP_PATH"
mkdir -p "${APP_BUNDLE}/Contents/MacOS" "${APP_BUNDLE}/Contents/Resources"

echo "==> Copying executables..."
cp "$MACOS_BIN" "${APP_BUNDLE}/Contents/MacOS/${APP_NAME}"
cp "$PROXY_BIN" "${APP_BUNDLE}/Contents/MacOS/mkv-remux-proxy"
chmod +x "${APP_BUNDLE}/Contents/MacOS/${APP_NAME}" "${APP_BUNDLE}/Contents/MacOS/mkv-remux-proxy"

echo "==> Bundling TorrServer (Apple Silicon)..."
TORRSERVER_SRC=""
if [[ -f "${REPO_ROOT}/vendor/bin/TorrServer-darwin-arm64" ]]; then
  TORRSERVER_SRC="${REPO_ROOT}/vendor/bin/TorrServer-darwin-arm64"
elif [[ -f "/opt/homebrew/bin/TorrServer" ]]; then
  TORRSERVER_SRC="/opt/homebrew/bin/TorrServer"
elif [[ -f "/opt/homebrew/bin/torrserver" ]]; then
  TORRSERVER_SRC="/opt/homebrew/bin/torrserver"
fi
if [[ -n "$TORRSERVER_SRC" ]]; then
  echo "    Embedding ${TORRSERVER_SRC} -> Contents/Resources/TorrServer"
  cp "$TORRSERVER_SRC" "${APP_BUNDLE}/Contents/Resources/TorrServer"
  chmod +x "${APP_BUNDLE}/Contents/Resources/TorrServer"
  xattr -d com.apple.quarantine "${APP_BUNDLE}/Contents/Resources/TorrServer" 2>/dev/null || true
else
  echo "    WARNING: TorrServer binary not found in vendor/bin or /opt/homebrew/bin; skipping bundle."
fi

echo "==> Bundling ffmpeg, ffprobe, and dovi_tool (standalone self-contained)..."
mkdir -p "${APP_BUNDLE}/Contents/Resources/bin"
for TOOL in ffmpeg ffprobe dovi_tool; do
  TOOL_SRC=""
  if [[ -f "${REPO_ROOT}/vendor/bin/${TOOL}" ]]; then
    TOOL_SRC="${REPO_ROOT}/vendor/bin/${TOOL}"
  elif [[ -f "/opt/homebrew/bin/${TOOL}" ]]; then
    TOOL_SRC="/opt/homebrew/bin/${TOOL}"
  fi
  if [[ -n "$TOOL_SRC" ]]; then
    echo "    Embedding ${TOOL_SRC} -> Contents/Resources/bin/${TOOL}"
    cp "$TOOL_SRC" "${APP_BUNDLE}/Contents/Resources/bin/${TOOL}"
    chmod +x "${APP_BUNDLE}/Contents/Resources/bin/${TOOL}"
    xattr -d com.apple.quarantine "${APP_BUNDLE}/Contents/Resources/bin/${TOOL}" 2>/dev/null || true
  else
    echo "    WARNING: ${TOOL} not found in vendor/bin or /opt/homebrew/bin; skipping."
  fi
done

echo "==> Writing Info.plist..."
cat > "${APP_BUNDLE}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleExecutable</key>
    <string>${APP_NAME}</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>CFBundleIdentifier</key>
    <string>${BUNDLE_ID}</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundleVersion</key>
    <string>${VERSION}</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Video Media</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>CFBundleTypeExtensions</key>
            <array>
                <string>mkv</string>
                <string>mp4</string>
                <string>mov</string>
                <string>m4v</string>
                <string>m3u8</string>
            </array>
        </dict>
    </array>
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key>
            <string>Magnet Link</string>
            <key>CFBundleURLSchemes</key>
            <array>
                <string>magnet</string>
            </array>
        </dict>
        <dict>
            <key>CFBundleURLName</key>
            <string>PrismPlayer URL</string>
            <key>CFBundleURLSchemes</key>
            <array>
                <string>prismplayer</string>
            </array>
        </dict>
    </array>
    <key>NSAppTransportSecurity</key>
    <dict>
        <key>NSAllowsArbitraryLoads</key>
        <true/>
        <key>NSAllowsLocalNetworking</key>
        <true/>
    </dict>
</dict>
</plist>
EOF

echo "==> Generating AppIcon.icns..."
ICONSET_DIR="${DIST_DIR}/AppIcon.iconset"
rm -rf "$ICONSET_DIR"
mkdir -p "$ICONSET_DIR"

swift - "$ICONSET_DIR" <<'SWIFT'
import AppKit
import Foundation

let outDir = CommandLine.arguments[1]
let sizes: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

for (name, px) in sizes {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil,
        pixelsWide: px,
        pixelsHigh: px,
        bitsPerSample: 8,
        samplesPerPixel: 4,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: .deviceRGB,
        bytesPerRow: 0,
        bitsPerPixel: 0
    )!
    rep.size = NSSize(width: px, height: px)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)

    let rect = NSRect(x: 0, y: 0, width: px, height: px)
    let inset = CGFloat(px) * 0.08
    let iconRect = rect.insetBy(dx: inset, dy: inset)
    let radius = CGFloat(px) * 0.21
    let bgPath = NSBezierPath(roundedRect: iconRect, xRadius: radius, yRadius: radius)

    // Netflix Cinema obsidian-black -> crimson-red gradient
    let grad = NSGradient(colors: [
        NSColor(calibratedRed: 0.05, green: 0.05, blue: 0.05, alpha: 1.0),
        NSColor(calibratedRed: 0.45, green: 0.03, blue: 0.05, alpha: 1.0),
        NSColor(calibratedRed: 0.90, green: 0.04, blue: 0.08, alpha: 1.0),
    ])!
    grad.draw(in: bgPath, angle: 45)

    // Crisp white prism play triangle
    let cx = rect.midX
    let cy = rect.midY
    let triSize = CGFloat(px) * 0.27
    let tri = NSBezierPath()
    tri.move(to: NSPoint(x: cx - triSize * 0.68, y: cy - triSize * 0.88))
    tri.line(to: NSPoint(x: cx + triSize * 1.02, y: cy))
    tri.line(to: NSPoint(x: cx - triSize * 0.68, y: cy + triSize * 0.88))
    tri.close()
    NSColor.white.setFill()
    tri.fill()

    // Subtle HDR glow ring
    NSColor(calibratedRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.18).setStroke()
    let border = NSBezierPath(roundedRect: iconRect.insetBy(dx: CGFloat(px) * 0.01, dy: CGFloat(px) * 0.01), xRadius: radius, yRadius: radius)
    border.lineWidth = max(1.0, CGFloat(px) * 0.012)
    border.stroke()

    NSGraphicsContext.restoreGraphicsState()
    let data = rep.representation(using: .png, properties: [:])!
    let dest = URL(fileURLWithPath: outDir).appendingPathComponent(name)
    try data.write(to: dest)
}
SWIFT

iconutil -c icns "$ICONSET_DIR" -o "${APP_BUNDLE}/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET_DIR"

echo "==> Ad-hoc code signing ${APP_NAME}.app..."
if [[ -f "${APP_BUNDLE}/Contents/Resources/TorrServer" ]]; then
  codesign --force --sign - "${APP_BUNDLE}/Contents/Resources/TorrServer"
fi
for TOOL in ffmpeg ffprobe dovi_tool; do
  if [[ -f "${APP_BUNDLE}/Contents/Resources/bin/${TOOL}" ]]; then
    codesign --force --sign - "${APP_BUNDLE}/Contents/Resources/bin/${TOOL}"
  fi
done
codesign --force --sign - "${APP_BUNDLE}/Contents/MacOS/mkv-remux-proxy"
codesign --force --sign - "${APP_BUNDLE}/Contents/MacOS/${APP_NAME}"
codesign --force --deep --sign - "$APP_BUNDLE"

echo "==> Creating update archive (${APP_NAME}-${VERSION}.zip)..."
/usr/bin/ditto -c -k --keepParent "$APP_BUNDLE" "$ZIP_PATH"

echo "==> Staging DMG contents..."
mkdir -p "$STAGE_DIR"
cp -R "$APP_BUNDLE" "${STAGE_DIR}/${APP_NAME}.app"
ln -s /Applications "${STAGE_DIR}/Applications"

cat > "${STAGE_DIR}/READ ME - First Launch.txt" <<'TXT'
PrismPlayer — 4K HDR / Dolby Vision / E-AC-3 Atmos Player (macOS Apple Silicon)

Install:
  Drag PrismPlayer.app into the Applications folder.

First Launch (ad-hoc signed):
  Right-click PrismPlayer.app -> Open -> Open

Everything Is Bundled Inside PrismPlayer.app (no Terminal or Homebrew required):
  - Rust remux proxy (mkv-remux-proxy)
  - ffmpeg + ffprobe (standalone static Apple Silicon builds)
  - dovi_tool (live Dolby Vision Profile 7 -> Profile 8.1 conversion)
  - TorrServer MatriX.152 (zero-config P2P magnet streaming sidecar)
TXT

echo "==> Building compressed DMG..."
hdiutil create \
  -volname "$APP_NAME" \
  -srcfolder "$STAGE_DIR" \
  -ov \
  -format UDZO \
  "$DMG_PATH"

rm -rf "$STAGE_DIR"

echo "==> Done!"
ls -lh "$DMG_PATH" "$ZIP_PATH"
