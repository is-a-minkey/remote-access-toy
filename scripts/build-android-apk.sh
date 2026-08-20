#!/usr/bin/env bash
set -euo pipefail

# Build, align, and sign the Android APK for this consent-based remote-support app.
# The only tool intentionally fetched from GitHub here is uber-apk-signer, which
# wraps Android SDK zipalign/apksigner so CI and local builds produce a packed,
# aligned, signed APK with the same command.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
ANDROID_DIR="$ROOT_DIR/src-tauri/gen/android"
APP_DIR="$ANDROID_DIR/app"
SIGNER_VERSION="${UBER_APK_SIGNER_VERSION:-1.3.0}"
TOOLS_DIR="$ROOT_DIR/.android-tools"
SIGNER_JAR="$TOOLS_DIR/uber-apk-signer-$SIGNER_VERSION.jar"
KEYSTORE_PATH="${ANDROID_KEYSTORE:-$ANDROID_DIR/remote-access-release.jks}"
KEYSTORE_BASE64="${ANDROID_KEY_BASE64:-}"
KEY_ALIAS="${ANDROID_KEY_ALIAS:-remoteaccess}"
KEY_PASSWORD="${ANDROID_KEY_PASSWORD:-changeit}"
STORE_PASSWORD="${ANDROID_STORE_PASSWORD:-$KEY_PASSWORD}"

command -v npm >/dev/null || { echo "npm is required" >&2; exit 1; }
command -v java >/dev/null || { echo "JDK 17+ is required" >&2; exit 1; }
command -v curl >/dev/null || { echo "curl is required" >&2; exit 1; }

cd "$ROOT_DIR"
npm install
npx tauri android init --ci

mkdir -p "$APP_DIR/src/main/java/com/example" "$APP_DIR/src/main/res/xml"
cp -r "$ROOT_DIR/android-staging/app/src/main/java/com/example/remoteaccess" \
  "$APP_DIR/src/main/java/com/example/"
cp "$ROOT_DIR/android-staging/app/src/main/res/xml/accessibility_service_config.xml" \
  "$APP_DIR/src/main/res/xml/"

python3 "$ROOT_DIR/scripts/merge-android-staging.py" "$APP_DIR/src/main"

npx tauri android build --apk --debug
APK_PATH="$(find "$APP_DIR/build/outputs/apk" -type f -name '*.apk' | sort | tail -n 1)"
if [[ -z "$APK_PATH" ]]; then
  echo "No APK produced under $APP_DIR/build/outputs/apk" >&2
  exit 1
fi

mkdir -p "$TOOLS_DIR"
if [[ ! -f "$SIGNER_JAR" ]]; then
  curl -fL \
    "https://github.com/patrickfav/uber-apk-signer/releases/download/v$SIGNER_VERSION/uber-apk-signer-$SIGNER_VERSION.jar" \
    -o "$SIGNER_JAR"
fi

if [[ ! -f "$KEYSTORE_PATH" && -n "$KEYSTORE_BASE64" ]]; then
  mkdir -p "$(dirname "$KEYSTORE_PATH")"
  printf '%s' "$KEYSTORE_BASE64" | base64 -d > "$KEYSTORE_PATH"
fi

if [[ ! -f "$KEYSTORE_PATH" ]]; then
  keytool -genkeypair -v \
    -keystore "$KEYSTORE_PATH" \
    -storepass "$STORE_PASSWORD" \
    -keypass "$KEY_PASSWORD" \
    -alias "$KEY_ALIAS" \
    -keyalg RSA \
    -keysize 4096 \
    -validity 10000 \
    -dname "CN=Remote Access Toy, OU=Development, O=Remote Access Toy, L=Local, ST=Local, C=US"
fi

java -jar "$SIGNER_JAR" \
  --apks "$APK_PATH" \
  --ks "$KEYSTORE_PATH" \
  --ksAlias "$KEY_ALIAS" \
  --ksPass "$STORE_PASSWORD" \
  --ksKeyPass "$KEY_PASSWORD" \
  --out "$ROOT_DIR/dist/android"

echo "Signed and aligned APK(s):"
find "$ROOT_DIR/dist/android" -type f \( -name '*aligned-debugSigned.apk' -o -name '*aligned-signed.apk' -o -name '*signed.apk' \) -print
