#!/bin/bash
# Build the Apple Silicon app, its local model bridge and the Chrome WASM rules.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$ROOT/dist"
APP_NAME="Memex in Browser.app"
APP="$DIST/$APP_NAME"
NATIVE_BUILD="$ROOT/native/target"
MODEL_BUILD="${MIB_MODEL_BUILD:-$ROOT/native/model/.build}"

REVISION=""
if [[ "$(git -C "$ROOT" rev-parse --show-toplevel 2>/dev/null || true)" == "$ROOT" ]]; then
  REVISION="$(git -C "$ROOT" rev-parse --verify HEAD)"
fi

verify_revision() {
  [[ -z "$REVISION" ]] && return 0
  if [[ "$(git -C "$ROOT" rev-parse --verify HEAD)" != "$REVISION" ||
        -n "$(git -C "$ROOT" status --porcelain --untracked-files=all)" ]]; then
    echo "Build the candidate from a clean source checkout at its recorded commit." >&2
    exit 2
  fi
}

verify_revision

if [[ "$(uname -m)" != arm64 ]]; then
  echo "build_app.sh: Apple Silicon only" >&2
  exit 1
fi

if [[ -z "${SIGN_IDENTITY:-}" ]]; then
  SIGN_IDENTITY="$(security find-identity -v -p codesigning | awk '/"Apple Development/ {print $2; exit}')"
fi
SIGN_IDENTITY="${SIGN_IDENTITY:--}"

"$ROOT/scripts/build_reading_rules.sh"
"${MIB_CARGO:-cargo}" build --locked --release --workspace --manifest-path "$ROOT/native/Cargo.toml" --target-dir "$NATIVE_BUILD"
swift build -c release --package-path "$ROOT/app"
swift build --force-resolved-versions -c release --package-path "$ROOT/native/model" --scratch-path "$MODEL_BUILD"
BIN="$(swift build -c release --package-path "$ROOT/app" --show-bin-path)"
MODEL_BIN="$(swift build -c release --package-path "$ROOT/native/model" --scratch-path "$MODEL_BUILD" --show-bin-path)"

mkdir -p "$DIST"
TEMP="$(mktemp -d "$DIST/.app.XXXXXXXX")"
trap 'rm -rf "$TEMP"' EXIT
STAGE="$TEMP/$APP_NAME"
MACOS="$STAGE/Contents/MacOS"
RESOURCES="$STAGE/Contents/Resources"
mkdir -p "$MACOS" "$RESOURCES"
cp "$BIN/MemexInBrowserApp" "$MACOS/"
cp "$NATIVE_BUILD/release/mib-core" "$NATIVE_BUILD/release/mib-relay" "$MACOS/"
cp "$MODEL_BIN/mib-model" "$MACOS/"
cp -R "$MODEL_BIN/mlx-swift_Cmlx.bundle" "$RESOURCES/"
cp "$ROOT/app/Info.plist" "$STAGE/Contents/"
verify_revision
if [[ -n "$REVISION" ]]; then
  printf '%s\n' "$REVISION" > "$RESOURCES/BuildRevision"
fi

sign() { codesign --force --options runtime --timestamp=none -s "$SIGN_IDENTITY" "$@"; }
for executable in "$MACOS"/*; do
  sign "$executable"
done
sign "$STAGE"
codesign --verify --strict --deep "$STAGE"

# Keep the prior local build until the replacement has been assembled and signed.
if [[ -e "$APP" ]]; then mv "$APP" "$TEMP/previous.app"; fi
if ! mv "$STAGE" "$APP"; then
  if [[ -e "$TEMP/previous.app" ]]; then mv "$TEMP/previous.app" "$APP"; fi
  exit 1
fi
echo "Verified local app: $APP"
