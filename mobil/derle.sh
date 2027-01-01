#!/bin/sh
# Telefon cekirdegini Android icin derler ve uygulamaya koyar.
set -e
cd "$(dirname "$0")/cekirdek"
N=C:/tools/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/windows-x86_64/bin
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=C:/tools/cemotex/target/mobil
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$N/aarch64-linux-android26-clang.cmd
export CC_aarch64_linux_android=$N/aarch64-linux-android26-clang.cmd AR_aarch64_linux_android=$N/llvm-ar.exe
export CARGO_PROFILE_RELEASE_LTO=thin
# Ses kutuphanesi (opus) icin.
export ANDROID_NDK_HOME=C:/tools/android-sdk/ndk/28.2.13676358 CMAKE_GENERATOR=Ninja CFLAGS_aarch64_linux_android="-ffile-prefix-map=$(cygpath -m "$HOME")=src"
# 16 KB bellek sayfali yeni telefonlar.
export CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384 --remap-path-prefix=$(cygpath -w "$HOME")=~"
cargo build --release --lib --target aarch64-linux-android -j ${J:-4}
D=../android/app/src/main/jniLibs/arm64-v8a
mkdir -p $D && cp C:/tools/cemotex/target/mobil/aarch64-linux-android/release/libcemo_cekirdek.so $D/
ls -la $D
