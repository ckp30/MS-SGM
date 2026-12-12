#!/usr/bin/env bash
set -euo pipefail

# MS-SGM release installer (download prebuilt release asset, verify checksum, install).
#
# Usage:
#   bash scripts/install-release.sh --repo owner/repo [--version latest|vX.Y.Z|X.Y.Z] [--mode stub|emp] [--user|--prefix /usr/local]
#
# Examples:
#   bash scripts/install-release.sh --repo owner/repo --user
#   bash scripts/install-release.sh --repo owner/repo --version v0.1.0 --mode stub --prefix /usr/local
#
# Notes:
# - Downloads release assets produced by scripts/package.sh naming convention.
# - Verifies SHA256 checksum by default.
# - Does NOT download or install blueprint docs.

REPO="${MS_SGM_REPO:-}"
VERSION="${MS_SGM_VERSION:-latest}"
MODE="${MS_SGM_MODE:-stub}"
PREFIX="${PREFIX:-/usr/local}"
USER_MODE=0
VERIFY=1
ASSET_BASE_URL="${MS_SGM_ASSET_BASE_URL:-}"

usage() {
  sed -n '1,40p' "$0"
}

log() { printf '%s\n' "$*"; }
err() { printf 'error: %s\n' "$*" >&2; }
die() { err "$*"; exit 1; }

need_cmd() {
  command -v "$1" >/dev/null 2>&1 || die "missing required command: $1"
}

download() {
  local url="$1" out="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fLSS --retry 3 --retry-delay 1 -o "$out" "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$out" "$url"
  else
    die "need curl or wget"
  fi
}

fetch_text() {
  local url="$1"
  if command -v curl >/dev/null 2>&1; then
    curl -fLSS --retry 3 --retry-delay 1 "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O - "$url"
  else
    die "need curl or wget"
  fi
}

while [ $# -gt 0 ]; do
  case "$1" in
    --repo) REPO="$2"; shift 2 ;;
    --version) VERSION="$2"; shift 2 ;;
    --mode) MODE="$2"; shift 2 ;;
    --prefix) PREFIX="$2"; shift 2 ;;
    --user) USER_MODE=1; PREFIX="${HOME}/.local"; shift ;;
    --asset-base-url) ASSET_BASE_URL="$2"; shift 2 ;;
    --no-verify) VERIFY=0; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die "unknown arg: $1" ;;
  esac
done

if [ "$USER_MODE" = "1" ]; then
  PREFIX="${HOME}/.local"
fi

case "$MODE" in
  stub|emp) ;;
  *) die "--mode must be stub or emp" ;;
esac

[ -n "$REPO" ] || die "--repo owner/repo is required (or set MS_SGM_REPO)"

need_cmd tar
need_cmd uname
need_cmd mktemp

OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH="$(uname -m)"
case "$ARCH" in
  amd64) ARCH="x86_64" ;;
  arm64) ARCH="aarch64" ;;
esac

case "$OS" in
  linux) ;;
  darwin) ;;
  *) die "unsupported OS: $OS (supported: linux, darwin)" ;;
esac

case "$ARCH" in
  x86_64|aarch64) ;;
  *) die "unsupported arch: $ARCH (supported: x86_64, aarch64)" ;;
esac

TMP="$(mktemp -d)"
cleanup() { rm -rf "$TMP"; }
trap cleanup EXIT

resolve_latest_tag() {
  local api="https://api.github.com/repos/${REPO}/releases/latest"
  local json
  json="$(fetch_text "$api")" || return 1
  # Minimal JSON parse without jq dependency.
  printf '%s\n' "$json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n1
}

TAG="$VERSION"
if [ "$VERSION" = "latest" ]; then
  TAG="$(resolve_latest_tag || true)"
  [ -n "$TAG" ] || die "could not resolve latest release tag for $REPO (set --version vX.Y.Z)"
fi

# Accept vX.Y.Z or X.Y.Z; package names use plain version.
PLAIN_VERSION="${TAG#v}"
ASSET="ms-sgm-${PLAIN_VERSION}-${OS}-${ARCH}-${MODE}.tar.gz"
CHECKSUM="${ASSET}.sha256"

if [ -n "$ASSET_BASE_URL" ]; then
  BASE_URL="${ASSET_BASE_URL%/}"
  ASSET_URL="$BASE_URL/$ASSET"
  CHECKSUM_URL="$BASE_URL/$CHECKSUM"
else
  ASSET_URL="https://github.com/${REPO}/releases/download/${TAG}/${ASSET}"
  CHECKSUM_URL="https://github.com/${REPO}/releases/download/${TAG}/${CHECKSUM}"
fi

log "==> MS-SGM release install"
log "    repo:    $REPO"
log "    tag:     $TAG"
log "    mode:    $MODE"
log "    os/arch: ${OS}/${ARCH}"
log "    prefix:  $PREFIX"
log "    asset:   $ASSET"

log "==> Downloading asset"
download "$ASSET_URL" "$TMP/$ASSET"

if [ "$VERIFY" = "1" ]; then
  log "==> Downloading checksum"
  download "$CHECKSUM_URL" "$TMP/$CHECKSUM"
  log "==> Verifying checksum"
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$TMP" && sha256sum -c "$CHECKSUM")
  elif command -v shasum >/dev/null 2>&1; then
    # Normalize checksum file format for shasum -c if needed.
    (cd "$TMP" && shasum -a 256 -c "$CHECKSUM")
  else
    die "no sha256sum/shasum found (use --no-verify to skip, not recommended)"
  fi
else
  log "==> Skipping checksum verification (--no-verify)"
fi

log "==> Extracting"
tar -xzf "$TMP/$ASSET" -C "$TMP"

# package.sh creates top-level ms-sgm-<version>-<os>-<arch>-<mode>/...
SRC_DIR="$TMP/ms-sgm-${PLAIN_VERSION}-${OS}-${ARCH}-${MODE}"
if [ ! -d "$SRC_DIR" ]; then
  # Fallback: find extracted dir containing bin/
  SRC_DIR="$(find "$TMP" -mindepth 1 -maxdepth 2 -type d -name 'bin' -printf '%h\n' | head -n1 || true)"
fi
[ -n "${SRC_DIR:-}" ] && [ -d "$SRC_DIR/bin" ] || die "extracted asset did not contain expected bin/ directory"

BIN_SRC="$SRC_DIR/bin"
CIRCUIT_SRC="$SRC_DIR/circuits"
BINDIR="$PREFIX/bin"
DATADIR="$PREFIX/share/ms-sgm"

for bin in ms-sgm-host stream_driver ms-sgm-encode; do
  [ -f "$BIN_SRC/$bin" ] || die "missing binary in asset: $bin"
done

mkdir -p "$BINDIR" "$DATADIR/circuits" "$DATADIR/docs"
install -m 0755 "$BIN_SRC/ms-sgm-host" "$BINDIR/ms-sgm-host"
install -m 0755 "$BIN_SRC/stream_driver" "$BINDIR/stream_driver"
install -m 0755 "$BIN_SRC/ms-sgm-encode" "$BINDIR/ms-sgm-encode"

if [ -f "$CIRCUIT_SRC/mem_guard_block.txt" ]; then
  install -m 0644 "$CIRCUIT_SRC/mem_guard_block.txt" "$DATADIR/circuits/mem_guard_block.txt"
fi
[ -f "$SRC_DIR/README.md" ] && install -m 0644 "$SRC_DIR/README.md" "$DATADIR/README.md" || true
[ -f "$SRC_DIR/docs/bytecode-format.md" ] && install -m 0644 "$SRC_DIR/docs/bytecode-format.md" "$DATADIR/docs/bytecode-format.md" || true
[ -f "$SRC_DIR/docs/adapter-contract.md" ] && install -m 0644 "$SRC_DIR/docs/adapter-contract.md" "$DATADIR/docs/adapter-contract.md" || true
[ -f "$SRC_DIR/config/config.example.env" ] && mkdir -p "$DATADIR/config" && install -m 0644 "$SRC_DIR/config/config.example.env" "$DATADIR/config/config.example.env" || true

log "==> Installed MS-SGM ($MODE) to $PREFIX"
log "  binaries: $BINDIR/{ms-sgm-host,stream_driver,ms-sgm-encode}"
log "  circuits: $DATADIR/circuits/mem_guard_block.txt"
log
log "If running outside the repo, set:"
log "  export MS_SGM_CIRCUIT_PATH=\"$DATADIR/circuits/mem_guard_block.txt\""
log
if [ "$MODE" = "stub" ]; then
  log "NOTE: stub builds are NOT malicious-secure (dev/plumbing only)."
else
  log "NOTE: EMP build requires compatible EMP runtime/toolchain environment."
fi
