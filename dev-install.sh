#!/usr/bin/env bash
set -euo pipefail

APP_NAME="Grab-it Dev"
IDENTIFIER="com.kerwincarpede.grabit.dev"
DEST="/Applications/${APP_NAME}.app"

open_after=1
version=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-open) open_after=0 ;;
    --version)
      version="${2:-}"
      [[ -n "$version" ]] || { echo "--version needs a value, such as 0.5.2" >&2; exit 2; }
      shift
      ;;
    -h | --help)
      cat <<'USAGE'
Builds Grab-it from this checkout as "Grab-it Dev" and (re)installs it in
/Applications, next to the released Grab-it, with its own settings, library
and macOS permissions.

Usage: ./dev-install.sh [--no-open] [--version X.Y.Z]
  --no-open        install without starting it
  --version X.Y.Z  stamp this version instead of the latest release tag

It signs with an Apple certificate from your keychain, or with a local
self-signed one it makes once and keeps. Set GRAB_IT_SIGNING_IDENTITY to pick
another identity.
USAGE
      exit 0
      ;;
    *)
      echo "Unknown option: $1 (try --help)" >&2
      exit 2
      ;;
  esac
  shift
done

if [[ "$(uname)" != "Darwin" ]]; then
  echo "This script installs a macOS app; run it on a Mac." >&2
  exit 1
fi

root="$(cd "$(dirname "$0")" && pwd)"
cd "$root/src/grab-it"

export PATH="$HOME/.cargo/bin:$PATH"
for tool in cargo npm; do
  command -v "$tool" >/dev/null || { echo "$tool is not installed or not on PATH." >&2; exit 1; }
done

if [[ -z "$version" ]]; then
  version="$(git -C "$root" tag --list 'v*' --sort=-v:refname | head -n 1)"
  version="${version#v}"
  if [[ -z "$version" ]]; then
    version="$(node -p 'require("./package.json").version')"
  fi
fi

LOCAL_IDENTITY="Grab-it Dev Local Signing"
LOCAL_KEYCHAIN="$HOME/Library/Keychains/grab-it-dev-signing.keychain-db"
LOCAL_SECRETS="$HOME/Library/Application Support/Grab-it Dev Signing"

make_local_identity() {
  echo "==> Making a local signing certificate (once): ${LOCAL_IDENTITY}"
  mkdir -p "$LOCAL_SECRETS"
  chmod 700 "$LOCAL_SECRETS"
  local work password
  work="$(mktemp -d)"
  password="$(/usr/bin/openssl rand -base64 24)"
  (
    umask 077
    printf '%s\n' "$password" > "$LOCAL_SECRETS/keychain-password"
  )
  cat > "$work/cert.cnf" <<CNF
[req]
distinguished_name = dn
prompt = no
[dn]
CN = ${LOCAL_IDENTITY}
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CNF
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 7300 \
    -config "$work/cert.cnf" -extensions ext \
    -keyout "$work/key.pem" -out "$work/cert.pem" 2>/dev/null
  /usr/bin/openssl pkcs12 -export -inkey "$work/key.pem" -in "$work/cert.pem" \
    -name "$LOCAL_IDENTITY" -out "$work/identity.p12" -passout "pass:$password"
  security create-keychain -p "$password" "$LOCAL_KEYCHAIN"
  security set-keychain-settings "$LOCAL_KEYCHAIN"
  security unlock-keychain -p "$password" "$LOCAL_KEYCHAIN"
  security import "$work/identity.p12" -k "$LOCAL_KEYCHAIN" -f pkcs12 \
    -P "$password" -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple:,codesign: \
    -s -k "$password" "$LOCAL_KEYCHAIN" >/dev/null
  rm -rf "$work"
}

use_local_identity() {
  [[ -f "$LOCAL_KEYCHAIN" ]] || make_local_identity
  security unlock-keychain -p "$(cat "$LOCAL_SECRETS/keychain-password")" "$LOCAL_KEYCHAIN"
  if ! security list-keychains -d user | grep -q "grab-it-dev-signing"; then
    # shellcheck disable=SC2046
    security list-keychains -d user -s "$LOCAL_KEYCHAIN" $(security list-keychains -d user | tr -d '"')
  fi
}

if [[ -n "${GRAB_IT_SIGNING_IDENTITY:-}" ]]; then
  identity="$GRAB_IT_SIGNING_IDENTITY"
else
  identity="$(security find-identity -v -p codesigning 2>/dev/null \
    | grep -oE '"(Apple Development|Developer ID Application): [^"]+"' | head -n 1 | tr -d '"' || true)"
  if [[ -z "$identity" ]]; then
    use_local_identity
    identity="$LOCAL_IDENTITY"
  fi
fi
echo "==> Signing as: ${identity}"

echo "==> Building ${APP_NAME} ${version} from $(git -C "$root" rev-parse --abbrev-ref HEAD) ($(git -C "$root" rev-parse --short HEAD))"
[[ -d "$root/node_modules" ]] || (cd "$root" && npm ci)
APPLE_SIGNING_IDENTITY="$identity" npm run tauri build -- --bundles app --config \
  "{\"productName\":\"${APP_NAME}\",\"version\":\"${version}\",\"identifier\":\"${IDENTIFIER}\"}"

bundle="$root/src/grab-it/src-tauri/target/release/bundle/macos/${APP_NAME}.app"
[[ -d "$bundle" ]] || { echo "The build did not produce ${bundle}." >&2; exit 1; }

requirement="$(codesign -d -r- "$bundle" 2>&1 || true)"
if [[ "$requirement" == *"cdhash"* ]] || ! codesign --verify --strict "$bundle" 2>/dev/null; then
  echo "The app was not signed with a lasting identity (${identity}):" >&2
  echo "$requirement" >&2
  exit 1
fi

if pgrep -f "${DEST}/Contents/MacOS/" >/dev/null; then
  echo "==> Quitting the running ${APP_NAME}"
  osascript -e "quit app \"${APP_NAME}\"" >/dev/null 2>&1 || true
  for _ in {1..20}; do
    pgrep -f "${DEST}/Contents/MacOS/" >/dev/null || break
    sleep 0.25
  done
  pkill -f "${DEST}/Contents/MacOS/" 2>/dev/null || true
fi

echo "==> Installing ${DEST}"
rm -rf "$DEST"
ditto "$bundle" "$DEST"

if pgrep -fx "target/debug/grab-it" >/dev/null || pgrep -f "/Grab-it.app/Contents/MacOS/" >/dev/null; then
  echo "Note: another Grab-it is running. Quit it first, or the two will fight over the hotkeys."
fi

echo "If macOS asks for Screen Recording again, allow it once: this signature is kept from now on."

if [[ $open_after -eq 1 ]]; then
  echo "==> Opening ${APP_NAME} (it starts in the menu bar)"
  open "$DEST"
fi
echo "Done."
