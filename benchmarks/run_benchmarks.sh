#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

echo "Building pace-cli (release)..."
cargo build --manifest-path "$REPO_ROOT/compiler/Cargo.toml" --release -p pace-cli

echo "Building pace-bench (pure Pace)..."
cd "$SCRIPT_DIR/pace_bench"
"$REPO_ROOT/compiler/target/release/pace" build src/main.pace

cd "$SCRIPT_DIR"
./pace_bench/build/main "$@"
