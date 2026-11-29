#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
xcrun -sdk macosx metal -fmodules-cache-path="${TMPDIR:-/tmp}/lumen-metal-cache" -c src/pathtrace.metal -o "${TMPDIR:-/tmp}/lumen-pathtrace.air"
cargo test --locked --release --test physics metal_ -- --ignored --nocapture --test-threads=1
cargo test --locked --release --lib metal_floating_lamp_matches_cpu -- --ignored --nocapture --test-threads=1
