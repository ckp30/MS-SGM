#!/usr/bin/env bash
set -euo pipefail

# Helper: detect EMP installation layout and print suggested build env vars.

echo "=== EMP detection ==="
echo

candidates=(
  "${EMP_PREFIX:-}"
  /usr/local
  /usr
  /opt/emp
  /opt/emp-toolkit
  "$HOME/emp"
  "$HOME/opt"
)

found_include=""
found_lib=""

for p in "${candidates[@]}"; do
  [[ -z "$p" ]] && continue
  if [[ -f "$p/include/emp-tool/emp-tool.h" ]]; then
    found_include="$p/include"
    if [[ -d "$p/lib64" ]]; then found_lib="$p/lib64"; else found_lib="$p/lib"; fi
    echo "Found EMP headers: $p/include/emp-tool/emp-tool.h"
    [[ -f "$p/include/emp-ot/emp-ot.h" ]] && echo "Found emp-ot:      $p/include/emp-ot/emp-ot.h"
    [[ -f "$p/include/emp-ag2pc/emp-ag2pc.h" ]] && echo "Found emp-ag2pc:   $p/include/emp-ag2pc/emp-ag2pc.h"
    [[ -f "$found_lib/libemp-tool.a" || -f "$found_lib/libemp-tool.so" ]] && echo "Found libemp-tool: $found_lib"
    [[ -f "$found_lib/libemp-ag2pc.a" || -f "$found_lib/libemp-ag2pc.so" ]] && echo "Found libemp-ag2pc:$found_lib"
    [[ -f "$found_lib/libemp-ot.a" || -f "$found_lib/libemp-ot.so" ]] && echo "Found libemp-ot:   $found_lib"
    echo
    echo "Suggested build env:"
    echo "  export MS_SGM_USE_EMP=1"
    echo "  export EMP_PREFIX=$p"
    echo "  export EMP_INCLUDE_DIR=$found_include"
    echo "  export EMP_LIB_DIR=$found_lib"
    echo
    echo "CMake:"
    echo "  cmake -S cpp -B cpp/build -DMS_SGM_USE_EMP=ON -DEMP_PREFIX=$p"
    echo
    echo "Cargo:"
    echo "  MS_SGM_USE_EMP=1 EMP_PREFIX=$p cargo build --manifest-path crates/ms-sgm-host/Cargo.toml"
    exit 0
  fi
done

echo "No EMP installation detected in common locations."
echo "Set EMP_PREFIX manually, e.g.:"
echo "  export EMP_PREFIX=/path/to/emp-install"
echo "  export EMP_INCLUDE_DIR=/path/to/include"
echo "  export EMP_LIB_DIR=/path/to/lib"
exit 1
