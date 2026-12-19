#!/bin/sh
set -eu
cd "$(dirname "$0")"
target=x86_64-unknown-linux-gnu
cargo zigbuild --release --locked --target "$target.2.35"
dir=$(mktemp -d "$PWD/target/package.XXXXXX")
for bin in gold-reader gold-collector; do
    file "target/$target/release/$bin" | grep -q 'ELF 64-bit.*x86-64'
    cp "target/$target/release/$bin" "$dir/"
done
cp ../../config.yaml ../../LICENSE smoke.py ready.py unit_switch.py RELEASE.md "$dir/"
cp -R units "$dir/"
cd "$dir"
shasum -a 256 gold-* config.yaml LICENSE *.py units/*.service RELEASE.md > SHA256SUMS
shasum -a 256 -c SHA256SUMS
COPYFILE_DISABLE=1 tar -czf gold-linux-x86_64.tar.gz gold-* config.yaml LICENSE *.py units/*.service RELEASE.md SHA256SUMS
echo "$dir"
shasum -a 256 gold-linux-x86_64.tar.gz
