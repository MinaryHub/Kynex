#!/bin/sh
# Creates a persistent Android release signing keystore for KYNEX (outside the
# public git repository) so every published APK shares the same signature and
# upgrades cleanly in-place on Android without uninstalling.
#
#   ./tools/android-keystore.sh            generate ~/.config/kynex/kynex-release.jks
#   ./tools/android-keystore.sh --github   also upload KYNEX_KEYSTORE_* secrets via gh
set -eu
umask 077

quote_sh() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

DIR="${KYNEX_KEYSTORE_DIR:-$HOME/.config/kynex}"
JKS="${KYNEX_KEYSTORE:-$DIR/kynex-release.jks}"
ENV_FILE="$DIR/kynex-android-signing.env"
ALIAS="${KYNEX_KEY_ALIAS:-kynex}"

mkdir -p "$DIR"
chmod 700 "$DIR"

if [ ! -f "$JKS" ]; then
  if [ -z "${KYNEX_KEYSTORE_PASSWORD:-}" ]; then
    KYNEX_KEYSTORE_PASSWORD="$(LC_ALL=C tr -dc 'A-Za-z0-9' </dev/urandom | head -c 32)"
  fi
  KYNEX_KEY_PASSWORD="${KYNEX_KEY_PASSWORD:-$KYNEX_KEYSTORE_PASSWORD}"
  keytool -genkeypair -v \
    -keystore "$JKS" \
    -storetype PKCS12 \
    -alias "$ALIAS" \
    -keyalg RSA \
    -keysize 4096 \
    -validity 9125 \
    -storepass "$KYNEX_KEYSTORE_PASSWORD" \
    -keypass "$KYNEX_KEY_PASSWORD" \
    -dname "CN=KYNEX, OU=Factory Simulation, O=SMIC, C=KR"
  chmod 600 "$JKS"
  {
    printf 'export KYNEX_KEYSTORE=%s\n' "$(quote_sh "$JKS")"
    printf 'export KYNEX_KEYSTORE_PASSWORD=%s\n' "$(quote_sh "$KYNEX_KEYSTORE_PASSWORD")"
    printf 'export KYNEX_KEY_ALIAS=%s\n' "$(quote_sh "$ALIAS")"
    printf 'export KYNEX_KEY_PASSWORD=%s\n' "$(quote_sh "$KYNEX_KEY_PASSWORD")"
  } >"$ENV_FILE"
  chmod 600 "$ENV_FILE"
  echo "Created keystore: $JKS"
  echo "Saved credentials: $ENV_FILE (back up both files safely!)"
else
  echo "Using existing keystore: $JKS"
  if [ -f "$ENV_FILE" ] && [ -z "${KYNEX_KEYSTORE_PASSWORD:-}" ]; then
    # shellcheck disable=SC1090
    . "$ENV_FILE"
  fi
fi

if [ "${1:-}" = "--github" ]; then
  : "${KYNEX_KEYSTORE_PASSWORD:?set KYNEX_KEYSTORE_PASSWORD or keep $ENV_FILE}"
  KYNEX_KEY_PASSWORD="${KYNEX_KEY_PASSWORD:-$KYNEX_KEYSTORE_PASSWORD}"
  REPO_ARG=""
  if [ -n "${GITHUB_REPOSITORY:-}" ]; then
    REPO_ARG="--repo $GITHUB_REPOSITORY"
  fi
  base64 <"$JKS" | tr -d '\r\n' | gh secret set KYNEX_KEYSTORE_BASE64 $REPO_ARG
  printf '%s' "$KYNEX_KEYSTORE_PASSWORD" | gh secret set KYNEX_KEYSTORE_PASSWORD $REPO_ARG
  printf '%s' "$ALIAS" | gh secret set KYNEX_KEY_ALIAS $REPO_ARG
  printf '%s' "$KYNEX_KEY_PASSWORD" | gh secret set KYNEX_KEY_PASSWORD $REPO_ARG
  echo "Configured GitHub Actions secrets: KYNEX_KEYSTORE_BASE64, KYNEX_KEYSTORE_PASSWORD, KYNEX_KEY_ALIAS, KYNEX_KEY_PASSWORD"
fi
