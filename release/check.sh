#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$PWD/target"}
export CARGO_TARGET_DIR

for component in app desktop-catalog drun-search native-wayland; do
    manifest="rust/$component/Cargo.toml"
    cargo fmt --manifest-path "$manifest" -- --check
    cargo test --manifest-path "$manifest" --locked --release
done
cargo build --manifest-path rust/app/Cargo.toml --locked --release --bins
cargo build --manifest-path rust/native-wayland/Cargo.toml --locked --release
bin="$CARGO_TARGET_DIR/release"
python3 -B -m unittest discover -s benchmarks/gui -p 'test_*.py'
python3 -B benchmarks/production/native_protocol_test.py "$bin/rofi-rs-native"
test "$("$bin/rofi-rs" --version)" = "rofi-rs 0.1.0"
test "$("$bin/rofi-rs-native" --version)" = "rofi-rs-native 0.1.0"
test "$(printf '%s\n' alpha 'Éditeur β' | "$bin/rofi-rs" --backend native -dmenu -i -dump -filter éd -format i:s)" = '1:Éditeur β'
