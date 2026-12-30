#!/bin/sh
# Builds the release packages for this computer's processor into dist/: an
# archive with the program and the C library, and the Python wheel.
# Needs cargo and maturin.
set -eu
cd "$(dirname "$0")"
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
name=linshang-ls372-$version-linux-$(uname -m)
target=${CARGO_TARGET_DIR:-target}

rm -rf dist
mkdir -p "dist/$name"
cargo build --locked --release -p linshang-ls372-cli -p linshang-ls372-capi
strip -o "dist/$name/ls372" "$target/release/ls372"
strip --strip-unneeded -o "dist/$name/libls372.so" "$target/release/libls372.so"
strip --strip-debug -o "dist/$name/libls372.a" "$target/release/libls372.a"
cp crates/linshang-ls372-capi/include/ls372.h crates/linshang-ls372-cli/70-ls372.rules \
    README.md LICENSE "dist/$name"
tar -C dist --owner=0 --group=0 -czf "dist/$name.tar.gz" "$name"
rm -r "dist/$name"

# maturin packs the licence only if it lies next to pyproject.toml.
cp LICENSE crates/linshang-ls372-python/
trap 'rm crates/linshang-ls372-python/LICENSE' EXIT
maturin build --locked --release --strip -m crates/linshang-ls372-python/Cargo.toml --out dist
