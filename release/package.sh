#!/bin/sh
set -eu

if [ "$#" -ne 1 ]; then
    echo "Usage: $0 NEW_OUTPUT_DIRECTORY" >&2
    exit 2
fi
output="$1"
mkdir -- "$output"
output="$(cd "$output" && pwd)"
root="$(cd "$(dirname "$0")/.." && pwd)"
name=rofi-rs-0.1.0
staging="$(mktemp -d)"
trap 'rm -rf "$staging"' EXIT
python3 -B "$root/release/export.py" "$staging/$name"
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --mode='u+rwX,go+rX,go-w' \
    -C "$staging" -cf "$staging/$name.tar" "$name"
gzip -n -c "$staging/$name.tar" > "$output/$name.tar.gz"
cd "$output"
sha256sum "$name.tar.gz" > SHA256SUMS
sha256sum -c SHA256SUMS
