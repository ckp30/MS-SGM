#!/usr/bin/env bash
set -euo pipefail

# Build & install EMP toolchain (emp-tool, emp-ot, emp-ag2pc) from the vendored
# source in ./emp. This is an explicit setup step (not run by default).
#
# Usage:
#   bash scripts/setup_emp.sh [--prefix /usr/local] [--jobs N] [--sudo] [--no-ag2pc]
#   bash scripts/setup_emp.sh --prefix "$HOME/.local"
#
# Deps (Ubuntu/Debian): build-essential cmake git libssl-dev libgmp-dev pkg-config
# (some layouts may also need libboost-all-dev / librelic-dev depending on version)

PREFIX="${EMP_PREFIX:-/usr/local}"
JOBS="${JOBS:-$(nproc 2>/dev/null || echo 2)}"
USE_SUDO=0
BUILD_AG2PC=1

while [ $# -gt 0 ]; do
  case "$1" in
    --prefix) PREFIX="$2"; shift 2 ;;
    --jobs|-j) JOBS="$2"; shift 2 ;;
    --sudo) USE_SUDO=1; shift ;;
    --no-ag2pc) BUILD_AG2PC=0; shift ;;
    -h|--help)
      sed -n '1,40p' "$0"; exit 0 ;;
    *) echo "unknown arg: $1" >&2; exit 2 ;;
  esac
done

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EMP_SRC="$ROOT/emp"
SUDO=""
if [ "$USE_SUDO" = "1" ]; then SUDO="sudo"; fi

need() { command -v "$1" >/dev/null 2>&1 || { echo "missing required command: $1" >&2; exit 1; }; }
need cmake
need make

for d in emp-tool emp-ot; do
  if [ ! -d "$EMP_SRC/$d" ]; then
    echo "missing vendored source: $EMP_SRC/$d" >&2
    exit 1
  fi
done
if [ "$BUILD_AG2PC" = "1" ] && [ ! -d "$EMP_SRC/emp-ag2pc" ]; then
  echo "missing vendored source: $EMP_SRC/emp-ag2pc" >&2
  exit 1
fi

echo "==> EMP setup"
echo "    prefix: $PREFIX"
echo "    jobs:   $JOBS"
echo "    source: $EMP_SRC"
echo

$SUDO mkdir -p "$PREFIX"

build_one() {
  local name="$1"
  local src="$EMP_SRC/$name"
  local build="$src/build"
  echo "==> Building $name"
  mkdir -p "$build"
  cmake -S "$src" -B "$build" \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX="$PREFIX" \
    -DCMAKE_PREFIX_PATH="$PREFIX"
  cmake --build "$build" -j "$JOBS"
  echo "==> Installing $name to $PREFIX"
  $SUDO cmake --install "$build"
  echo
}

build_one emp-tool
build_one emp-ot
if [ "$BUILD_AG2PC" = "1" ]; then
  build_one emp-ag2pc
fi

echo "==> EMP setup complete."
echo
echo "Detected layout (if installed):"
echo "  headers: $PREFIX/include/emp-tool/emp-tool.h"
echo "  libs:    $PREFIX/lib or $PREFIX/lib64"
echo
echo "Suggested env for MS-SGM EMP build:"
echo "  export MS_SGM_USE_EMP=1"
echo "  export EMP_PREFIX=$PREFIX"
echo "  export EMP_INCLUDE_DIR=$PREFIX/include"
echo "  if [ -d \"$PREFIX/lib64\" ]; then export EMP_LIB_DIR=\"$PREFIX/lib64\"; else export EMP_LIB_DIR=\"$PREFIX/lib\"; fi"
