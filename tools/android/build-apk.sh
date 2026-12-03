#!/usr/bin/env bash
# Builds a debug-signed arm64 APK of the workshop (docs/ANDROID_POC.md).
#   tools/android/build-apk.sh [--install]
# Env: ANDROID_HOME, ANDROID_NDK_HOME, PROFILE (release|dev, default release),
#      CONTENT_ZIP (default build/ra2-playtest-content.zip)
# Release builds (CI): PACKAGE (application id), APP_LABEL, VERSION_NAME, VERSION_CODE, and a signing key
#      ANDROID_KEYSTORE / ANDROID_KEYSTORE_PASSWORD / ANDROID_KEY_ALIAS. Without a keystore the
#      APK is signed with the local debug key.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT=$PWD
SDK=${ANDROID_HOME:-${LOCALAPPDATA:-$HOME/AppData/Local}/Android/Sdk}
export ANDROID_HOME=$SDK
NDK=${ANDROID_NDK_HOME:-$(ls -d "$SDK"/ndk/*27* 2>/dev/null | sort | tail -1)}
[ -d "$NDK" ] || { echo "NDK r27 not found (set ANDROID_NDK_HOME)"; exit 1; }
export ANDROID_NDK_HOME=$NDK
BT=$(ls -d "$SDK"/build-tools/* | sort -V | tail -1)
JAR=$(ls -d "$SDK"/platforms/android-* | sort -V | head -1)/android.jar
PROFILE=${PROFILE:-release}
CONTENT=${CONTENT_ZIP:-build/ra2-playtest-content.zip}
OUT=build/android
EXT=; case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) EXT=.exe; BATX=.bat;; *) BATX=;; esac
PY=$(command -v python3 || command -v python)
JAVA_HOME_DIR=${JAVA_HOME:-}
if [ -z "$JAVA_HOME_DIR" ] && [ -d "/c/Program Files/Android/Android Studio/jbr" ]; then
  JAVA_HOME_DIR="/c/Program Files/Android/Android Studio/jbr"
fi
[ -n "$JAVA_HOME_DIR" ] && export JAVA_HOME="$JAVA_HOME_DIR" && export PATH="$JAVA_HOME/bin:$PATH"

[ -f "$CONTENT" ] || { echo "Missing $CONTENT (see docs/PLAYTEST.md)"; exit 1; }
EXPECTED=09548f304935172a7459165856511a500278da65c302ba7ada7d983be1f50ce7
ACTUAL=$(sha256sum "$CONTENT" | cut -d' ' -f1)
[ "$ACTUAL" = "$EXPECTED" ] || { echo "SHA-256 mismatch for $CONTENT"; exit 1; }

# Android 15+ devices may use 16 KB pages.
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
PFLAG=--release; PDIR=release
[ "$PROFILE" = dev ] && { PFLAG=; PDIR=debug; }
cargo ndk -t arm64-v8a -P 29 rustc --lib --crate-type cdylib $PFLAG
SO=target/aarch64-linux-android/$PDIR/libra2_rs.so
[ -f "$SO" ] || { echo "Missing $SO"; exit 1; }

rm -rf "$OUT"; mkdir -p "$OUT"
MANIFEST=tools/android/AndroidManifest.xml
if [ -n "${APP_LABEL:-}" ]; then
  MANIFEST="$OUT/AndroidManifest.xml"
  sed "s|android:label=\"[^\"]*\"|android:label=\"$APP_LABEL\"|" tools/android/AndroidManifest.xml > "$MANIFEST"
fi
"$BT/aapt2$EXT" link -o "$OUT/base.apk" -I "$JAR" --manifest "$MANIFEST" \
  --min-sdk-version 29 --target-sdk-version 34   --version-code "${VERSION_CODE:-1}" --version-name "${VERSION_NAME:-0.1.0-poc}"   ${PACKAGE:+--rename-manifest-package "$PACKAGE"}
echo "$ACTUAL" > "$OUT/content.id"
"$PY" - "$OUT" "$SO" "$CONTENT" <<'PYEOF'
import sys, zipfile
out, so, content = sys.argv[1:4]
with zipfile.ZipFile(out + "/base.apk") as src, zipfile.ZipFile(out + "/unaligned.apk", "w", zipfile.ZIP_DEFLATED) as dst:
    for item in src.infolist():
        dst.writestr(item, src.read(item.filename))
    # Stored (uncompressed): the loader maps the library and AAsset seeks inside the zip.
    dst.write(so, "lib/arm64-v8a/libra2_rs.so", compress_type=zipfile.ZIP_STORED)
    dst.write(content, "assets/content.zip", compress_type=zipfile.ZIP_STORED)
    dst.write(out + "/content.id", "assets/content.id", compress_type=zipfile.ZIP_STORED)
PYEOF
"$BT/zipalign$EXT" -f -P 16 4 "$OUT/unaligned.apk" "$OUT/aligned.apk"
if [ -n "${ANDROID_KEYSTORE:-}" ]; then
  : "${ANDROID_KEYSTORE_PASSWORD:?set ANDROID_KEYSTORE_PASSWORD}"
  "$BT/apksigner$BATX" sign --ks "$ANDROID_KEYSTORE" --ks-pass env:ANDROID_KEYSTORE_PASSWORD     --key-pass env:ANDROID_KEYSTORE_PASSWORD --ks-key-alias "${ANDROID_KEY_ALIAS:-ra2-release}"     --out "$OUT/ra2-rs.apk" "$OUT/aligned.apk"
else
  KS=$HOME/.android/debug.keystore
  if [ ! -f "$KS" ]; then
    mkdir -p "$(dirname "$KS")"
    keytool -genkeypair -keystore "$KS" -storepass android -keypass android -alias androiddebugkey       -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
  fi
  "$BT/apksigner$BATX" sign --ks "$KS" --ks-pass pass:android --key-pass pass:android     --ks-key-alias androiddebugkey --out "$OUT/ra2-rs.apk" "$OUT/aligned.apk"
fi
ls -l "$OUT/ra2-rs.apk"
if [ "${1:-}" = "--install" ]; then
  ADB="$SDK/platform-tools/adb$EXT"
  "$ADB" install -r "$OUT/ra2-rs.apk"
  "$ADB" shell am start -n "${PACKAGE:-dev.ra2rs.poc}/android.app.NativeActivity"
  echo "logs: $ADB logcat | grep -iE 'ra2|rust|bevy|wgpu|panic'"
fi
