#!/usr/bin/env bash
set -euo pipefail

# MS-SGM installer
# Usage:
#   bash scripts/install.sh                                # default: auto setup+build (stub) + install
#   bash scripts/install.sh [--prefix /usr/local] [--user]
#   bash scripts/install.sh --mode emp [--setup-emp] [--emp-prefix /usr/local]
#   bash scripts/install.sh --from-dist ./ms-sgm-<ver>-... [--prefix ...]
#
# Default (from source): configure/build missing binaries automatically, then install.
# Existing options are preserved.

PREFIX="${PREFIX:-/usr/local}"
FROM_DIST=""
USER_MODE=0
SETUP_EMP=0
EMP_PREFIX_ARG=""
MODE="${MS_SGM_INSTALL_MODE:-stub}"   # stub|emp
AUTO_BUILD=1
FORCE_BUILD=0

while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) PREFIX="$2"; shift 2 ;;
    --user) USER_MODE=1; PREFIX="${HOME}/.local"; shift ;;
    --from-dist) FROM_DIST="$2"; shift 2 ;;
    --setup-emp) SETUP_EMP=1; shift ;;
    --emp-prefix) EMP_PREFIX_ARG="$2"; shift 2 ;;
    --mode) MODE="$2"; shift 2 ;;
    --build) FORCE_BUILD=1; AUTO_BUILD=1; shift ;;
    --no-build) AUTO_BUILD=0; shift ;;
    -h|--help)
      sed -n '1,40p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

BINDIR="$PREFIX/bin"
DATADIR="$PREFIX/share/ms-sgm"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

have_bins() {
  local dir="$1"
  [ -f "$dir/ms-sgm-host" ] && [ -f "$dir/stream_driver" ] && [ -f "$dir/ms-sgm-encode" ]
}

if [ -n "$FROM_DIST" ]; then
  SRC="$FROM_DIST"
  BIN_SRC="$SRC/bin"
  CIRCUIT_SRC="$SRC/circuits"
else
  SRC="$ROOT"
  BIN_SRC="$ROOT/target/release"
  CIRCUIT_SRC="$ROOT/circuits"
fi

# Optional/automatic EMP setup for EMP mode (source build flow).
if [ -z "$FROM_DIST" ] && [ "$MODE" = "emp" ]; then
  SETUP_EMP=1
fi
if [ "$SETUP_EMP" = "1" ]; then
  EMP_PREFIX_USE="${EMP_PREFIX_ARG:-${EMP_PREFIX:-$PREFIX}}"
  echo "==> Setting up EMP toolchain (emp-tool, emp-ot, emp-ag2pc)"
  bash "$ROOT/scripts/setup_emp.sh" --prefix "$EMP_PREFIX_USE"
  export EMP_PREFIX="$EMP_PREFIX_USE"
  export EMP_INCLUDE_DIR="${EMP_INCLUDE_DIR:-$EMP_PREFIX/include}"
  if [ -z "${EMP_LIB_DIR:-}" ]; then
    if [ -d "$EMP_PREFIX/lib64" ]; then export EMP_LIB_DIR="$EMP_PREFIX/lib64"; else export EMP_LIB_DIR="$EMP_PREFIX/lib"; fi
  fi
fi

# Default bootstrap: build from source when binaries are missing.
if [ -z "$FROM_DIST" ]; then
  if [ "$FORCE_BUILD" = "1" ] || { [ "$AUTO_BUILD" = "1" ] && ! have_bins "$BIN_SRC"; }; then
    command -v cargo >/dev/null 2>&1 || { echo "missing required command: cargo (install Rust toolchain)" >&2; exit 1; }
    echo "==> Building MS-SGM binaries (mode=$MODE)"
    if [ "$MODE" = "emp" ]; then
      (cd "$ROOT" && MS_SGM_USE_EMP=1 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml)
      (cd "$ROOT" && MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-encoder/Cargo.toml)
    else
      (cd "$ROOT" && MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-host/Cargo.toml)
      (cd "$ROOT" && MS_SGM_USE_EMP=0 cargo build --release --manifest-path crates/ms-sgm-encoder/Cargo.toml)
    fi
  fi
fi

for bin in ms-sgm-host stream_driver ms-sgm-encode; do
  if [ ! -f "$BIN_SRC/$bin" ]; then
    echo "missing binary: $BIN_SRC/$bin" >&2
    echo "Build failed or binaries unavailable. For source installs run: bash scripts/install.sh (default auto-build) or make build-stub" >&2
    exit 1
  fi
done

mkdir -p "$BINDIR" "$DATADIR/circuits" "$DATADIR/docs"
install -m 0755 "$BIN_SRC/ms-sgm-host" "$BINDIR/ms-sgm-host"
install -m 0755 "$BIN_SRC/stream_driver" "$BINDIR/stream_driver"
install -m 0755 "$BIN_SRC/ms-sgm-encode" "$BINDIR/ms-sgm-encode"
install -m 0644 "$CIRCUIT_SRC/mem_guard_block.txt" "$DATADIR/circuits/mem_guard_block.txt"
[ -f "$SRC/README.md" ] && install -m 0644 "$SRC/README.md" "$DATADIR/README.md" || true
[ -f "$SRC/docs/bytecode-format.md" ] && install -m 0644 "$SRC/docs/bytecode-format.md" "$DATADIR/docs/bytecode-format.md" || true
[ -f "$SRC/docs/adapter-contract.md" ] && install -m 0644 "$SRC/docs/adapter-contract.md" "$DATADIR/docs/adapter-contract.md" || true

echo "Installed MS-SGM to $PREFIX"
echo "  binaries: $BINDIR/{ms-sgm-host,stream_driver,ms-sgm-encode}"
echo "  circuits: $DATADIR/circuits/mem_guard_block.txt"
echo
echo "If running outside the repo, set:"
echo "  export MS_SGM_CIRCUIT_PATH=\"$DATADIR/circuits/mem_guard_block.txt\""
echo
echo "NOTE: stub builds are NOT malicious-secure (dev/plumbing only)."
