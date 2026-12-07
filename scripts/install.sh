#!/usr/bin/env bash
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
BINDIR="$PREFIX/bin"

cargo build --release
mkdir -p "$BINDIR"
install -m 755 target/release/tim "$BINDIR/tim"
echo "Installed tim to $BINDIR/tim"
