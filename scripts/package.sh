#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1:-$(grep -m1 '^version' "$ROOT/Cargo.toml" | sed 's/.*"\(.*\)".*/\1/')}"
OS="${2:-$(uname -s | tr A-Z a-z)}"
ARCH="${3:-$(uname -m)}"
MODE="${MS_SGM_PACKAGE_MODE:-stub}" # stub|emp (label only; build mode is up to caller)

DIST="$ROOT/dist"
NAME="ms-sgm-${VERSION}-${OS}-${ARCH}-${MODE}"
STAGE="$DIST/$NAME"

mkdir -p "$STAGE/bin" "$STAGE/circuits" "$STAGE/docs" "$STAGE/scripts" "$STAGE/examples" "$STAGE/config"

for bin in ms-sgm-host stream_driver ms-sgm-encode; do
  if [ ! -f "$ROOT/target/release/$bin" ]; then
    echo "missing $ROOT/target/release/$bin (build first)" >&2
    exit 1
  fi
  install -m 0755 "$ROOT/target/release/$bin" "$STAGE/bin/$bin"
done

install -m 0644 "$ROOT/README.md" "$STAGE/"
# Local-only sensitive doc: include only when explicitly requested.
if [ "${MS_SGM_INCLUDE_BLUEPRINT:-0}" = "1" ] && [ -f "$ROOT/blueprint-arsitektur-ms-sgm.md" ]; then
  install -m 0644 "$ROOT/blueprint-arsitektur-ms-sgm.md" "$STAGE/"
fi
install -m 0644 "$ROOT/config.example.env" "$STAGE/config/" 2>/dev/null || true
install -m 0644 "$ROOT/circuits/mem_guard_block.txt" "$STAGE/circuits/"
install -m 0644 "$ROOT/docs/"*.md "$STAGE/docs/" 2>/dev/null || true
install -m 0755 "$ROOT/scripts/detect_emp.sh" "$STAGE/scripts/" 2>/dev/null || true
cp -r "$ROOT/examples/." "$STAGE/examples/" 2>/dev/null || true

cat > "$STAGE/INSTALL.txt" <<EOF
MS-SGM ${VERSION} (${MODE})

Install (user):
  mkdir -p ~/.local/bin ~/.local/share/ms-sgm
  cp bin/* ~/.local/bin/
  cp -r circuits ~/.local/share/ms-sgm/
  export MS_SGM_CIRCUIT_PATH="\$HOME/.local/share/ms-sgm/circuits/mem_guard_block.txt"

Install (system):
  sudo cp bin/* /usr/local/bin/
  sudo mkdir -p /usr/local/share/ms-sgm
  sudo cp -r circuits /usr/local/share/ms-sgm/

Notes:
- mode=${MODE}. Stub build is NOT malicious-secure (plumbing/dev only).
- EMP/secure build requires EMP toolchain libs; see README.md.
EOF

tar -C "$DIST" -czf "$DIST/${NAME}.tar.gz" "$NAME"
(cd "$DIST" && sha256sum "${NAME}.tar.gz" > "${NAME}.tar.gz.sha256")
rm -rf "$STAGE"
echo "Created: $DIST/${NAME}.tar.gz"
