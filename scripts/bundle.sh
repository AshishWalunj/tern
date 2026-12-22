#!/bin/sh
# Build Tern.app (release).
#   --universal  one app for Apple silicon and Intel Macs (releases are built this way)
#   --install    copy it into /Applications
#   --zip        also make target/app.noindex/Tern-macos.zip and its .sha256: what the updater, the install
#                script and Homebrew download
#   --dmg        also make target/app.noindex/Tern.dmg and its .sha256: what the website's download button gets
#   --locked     build with the versions in Cargo.lock only (CI)
# It is built in a folder ending in .noindex, so Spotlight does not list it next to the installed app.
set -eu
cd "$(dirname "$0")/.."
export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"

UNIVERSAL=0 INSTALL=0 ZIP=0 DMG=0 LOCKED=
for arg in "$@"; do
  case $arg in
    --universal) UNIVERSAL=1 ;;
    --install) INSTALL=1 ;;
    --zip) ZIP=1 ;;
    --dmg) DMG=1 ;;
    --locked) LOCKED=--locked ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done

OUT=target/app.noindex
APP=$OUT/Tern.app
mkdir -p "$OUT"
if [ $UNIVERSAL = 1 ]; then
  # Both architectures in one program: one download for every Mac, and the updater needs no choice.
  TARGETS="aarch64-apple-darwin x86_64-apple-darwin"
  if command -v rustup >/dev/null; then rustup target add $TARGETS >/dev/null 2>&1 || true; fi
  for t in $TARGETS; do cargo build --release $LOCKED --target "$t"; done
  BIN=$OUT/tern-universal
  lipo -create -output "$BIN" target/aarch64-apple-darwin/release/tern target/x86_64-apple-darwin/release/tern
else
  cargo build --release $LOCKED
  BIN=target/release/tern
fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/bin"
cp "$BIN" "$APP/Contents/MacOS/Tern"
cp bin/tern "$APP/Contents/Resources/bin/tern"
chmod +x "$APP/Contents/Resources/bin/tern"

# App icon from the shared 1024px PNG.
ICONSET=$OUT/Tern.iconset
rm -rf "$ICONSET" && mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s assets/icon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) assets/icon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/Tern.icns"
rm -rf "$ICONSET"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Its document types let the Dock icon take files and folders, which macOS otherwise refuses. Tern must not become
# the default app for any: "Alternate" ranks below the TextEdit and Finder of every Mac, which open all text and
# folders, and public.data (any file) is a wildcard that never makes a default. Alternate alone isn't enough: an app
# that is the only one to claim a type becomes its default, so claim no narrower type. public.text is what puts Tern
# in Finder's Open With for text files.
# MallocLargeCache=0: macOS otherwise keeps the memory Tern frees, and after a few pictures and big files were closed,
# half of what Tern held was that. It is read before a program starts, so Tern can't set it itself.
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Tern</string>
  <key>CFBundleDisplayName</key><string>Tern</string>
  <key>CFBundleIdentifier</key><string>dev.tern.terminal</string>
  <key>CFBundleExecutable</key><string>Tern</string>
  <key>CFBundleIconFile</key><string>Tern</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Dictation, and programs you run in Tern that listen, such as Claude Code's /voice, use the microphone.</string>
  <key>NSSpeechRecognitionUsageDescription</key><string>Dictation turns what you say into text, on this Mac when its language allows.</string>
  <key>LSEnvironment</key><dict><key>MallocLargeCache</key><string>0</string></dict>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>File or folder</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>public.data</string><string>public.text</string><string>public.folder</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST

# Ad-hoc signature. Downloaded with curl (the install script, or Tern's own updater) or Homebrew (its cask
# clears the quarantine flag) it opens as is; downloaded with a browser, macOS asks once (System Settings →
# Privacy & Security → Open Anyway). A Developer ID and notarization would avoid that.
codesign --force --deep --sign - "$APP"
echo "Built $APP ($(du -sh "$APP" | cut -f1); $(lipo -archs "$APP/Contents/MacOS/Tern"))"

if [ $ZIP = 1 ]; then
  # The zip Tern's updater and scripts/install.sh download, with its checksum next to it.
  rm -f "$OUT/Tern-macos.zip" "$OUT/Tern-macos.zip.sha256"
  ditto -c -k --keepParent "$APP" "$OUT/Tern-macos.zip"
  (cd "$OUT" && shasum -a 256 Tern-macos.zip > Tern-macos.zip.sha256)
  echo "Zipped $OUT/Tern-macos.zip ($(du -h "$OUT/Tern-macos.zip" | cut -f1)), version $VERSION"
fi

if [ $DMG = 1 ]; then
  # A disk image with Tern and a link to Applications, to drag it onto. Made blank, filled while mounted,
  # then compressed: `hdiutil create -srcfolder` fails with "Resource busy" on macOS 27.
  RW=$OUT/Tern-rw.dmg
  MNT=$OUT/dmg-mount
  rm -f "$RW" "$OUT/Tern.dmg" "$OUT/Tern.dmg.sha256"
  hdiutil create -quiet -size "$(($(du -sm "$APP" | cut -f1) + 20))m" -fs HFS+ -volname Tern -ov "$RW"
  mkdir -p "$MNT"
  hdiutil attach -quiet -nobrowse -noautoopen -mountpoint "$MNT" "$RW"
  ditto "$APP" "$MNT/Tern.app"
  ln -s /Applications "$MNT/Applications"
  # Something (Spotlight, an antivirus) can still hold the new volume for a moment.
  for try in 1 2 3 4 5; do
    hdiutil detach -quiet "$MNT" && break
    [ $try = 5 ] && hdiutil detach -quiet -force "$MNT"
    sleep 2
  done
  hdiutil convert -quiet "$RW" -format UDZO -o "$OUT/Tern.dmg"
  rm -f "$RW"
  rmdir "$MNT" 2>/dev/null || true
  (cd "$OUT" && shasum -a 256 Tern.dmg > Tern.dmg.sha256)
  echo "Made $OUT/Tern.dmg ($(du -h "$OUT/Tern.dmg" | cut -f1))"
fi

if [ $INSTALL = 1 ]; then
  # Replace the installed copy in one step, so a half-copied app is never left behind.
  ditto "$APP" /Applications/Tern.app.new
  rm -rf /Applications/Tern.app
  mv /Applications/Tern.app.new /Applications/Tern.app
  echo "Installed /Applications/Tern.app"
fi
