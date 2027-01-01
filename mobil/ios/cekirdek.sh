#!/bin/sh
# Mac'te: telefon cekirdegini verilen hedef icin derler. sh cekirdek.sh aarch64-apple-ios-sim
set -e
cd "$(dirname "$0")/../cekirdek"
export IPHONEOS_DEPLOYMENT_TARGET=16.0 CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../target/mobil}"
rustup target add "$1"
cargo rustc --release --lib --crate-type staticlib --target "$1" --locked
mkdir -p "../ios/lib/$1" && cp "$CARGO_TARGET_DIR/$1/release/libcemo_cekirdek.a" "../ios/lib/$1/"
