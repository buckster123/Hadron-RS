#!/usr/bin/env bash
# Bootstrapper: builds & installs hadron, hadron-mcp, and hadron-acp alongside cerebro-mcp.
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local/bin}"
mkdir -p "$PREFIX"

echo "==> Building Hadron-RS release binaries..."
cargo build --release --workspace

for bin in hadron hadron-mcp hadron-acp; do
  install -m 755 "target/release/$bin" "$PREFIX/$bin"
  echo "    + installed $PREFIX/$bin"
done

if command -v cerebro-mcp >/dev/null 2>&1 || [ -x "$HOME/.local/bin/cerebro-mcp" ] || [ -x "/usr/local/bin/cerebro-mcp" ]; then
  echo "==> Detected existing cerebro-mcp companion binary."
  "$PREFIX/hadron" setup
else
  echo "==> cerebro-mcp not found; provisioning from buckster123/CerebroCortex-RS..."
  "$PREFIX/hadron" setup --install-cerebro
fi

"$PREFIX/hadron" doctor
