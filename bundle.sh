#!/bin/zsh
# Compila y empaqueta dist/Brisa.app. Con --install la copia a /Applications.
set -e
cd "${0:A:h}"
cargo build --release
app=dist/Brisa.app
mkdir -p $app/Contents/{MacOS,Resources}
# Archivo nuevo: sobrescribir el binario de una app abierta la haría fallar.
rm -f $app/Contents/MacOS/brisa
cp target/release/brisa $app/Contents/MacOS/brisa
[[ -f assets/Brisa.icns ]] && cp assets/Brisa.icns $app/Contents/Resources/
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > $app/Contents/Info.plist <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Brisa</string>
  <key>CFBundleDisplayName</key><string>Brisa</string>
  <key>CFBundleIdentifier</key><string>dev.brisa.terminal</string>
  <key>CFBundleExecutable</key><string>brisa</string>
  <key>CFBundleIconFile</key><string>Brisa</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict></plist>
PLIST
codesign --force --sign - $app
echo "Listo: $PWD/$app"
if [[ $1 == --install ]]; then
  rm -f /Applications/Brisa.app/Contents/MacOS/brisa
  ditto $app /Applications/Brisa.app
  echo "Instalada en /Applications/Brisa.app"
fi
