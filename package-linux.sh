#!/bin/sh
# Build the Linux download: dist/sokuvert-VERSION-linux-ARCH.tar.gz and its checksum.
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
name="sokuvert-$version-linux-$(uname -m)"
# Keep the builder's own directories out of the program.
RUSTFLAGS="--remap-path-prefix=$PWD=/build --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo" \
    cargo build --release --locked --package sokuvert --target-dir target/package
rm -rf "dist/$name"
mkdir -p "dist/$name"
install -m755 target/package/release/sokuvert "dist/$name/"
install -m644 LICENSE THIRD-PARTY-LICENSES.txt "dist/$name/"
"dist/$name/sokuvert" --version
tar -C dist --owner=0 --group=0 --numeric-owner -czf "dist/$name.tar.gz" "$name"
rm -rf "dist/$name"
(cd dist && sha256sum "$name.tar.gz" | tee SHA256SUMS)
