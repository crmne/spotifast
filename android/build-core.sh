#!/bin/sh
# Builds the Rust core for the ABIs named on the command line, into the
# directory Gradle packages native libraries from.
#   build-core.sh <output dir> armeabi-v7a arm64-v8a x86_64
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=$1
shift
sdk=${ANDROID_HOME:-$HOME/Android/Sdk}
ndk=${ANDROID_NDK_HOME:-$sdk/ndk/28.2.13676358}
host=$(uname -s | tr '[:upper:]' '[:lower:]')-x86_64
bin=$ndk/toolchains/llvm/prebuilt/$host/bin
# Fire OS 6, the oldest this supports.
api=25
export PATH="$HOME/.cargo/bin:$PATH"

target_of() {
    case $1 in
        armeabi-v7a) echo armv7-linux-androideabi ;;
        arm64-v8a) echo aarch64-linux-android ;;
        x86_64) echo x86_64-linux-android ;;
        *) echo "unknown ABI $1" >&2; return 2 ;;
    esac
}

# One cargo run for every target, so they share its job slots.
targets=
for abi in "$@"; do
    target=$(target_of "$abi")
    targets="$targets --target $target"
    clang=$bin/$(echo "$target" | sed 's/^armv7-/armv7a-/')$api-clang
    under=$(echo "$target" | tr - _)
    upper=$(echo "$under" | tr '[:lower:]' '[:upper:]')
    export "CC_$under=$clang" "AR_$under=$bin/llvm-ar" "CARGO_TARGET_${upper}_LINKER=$clang" \
        "CARGO_TARGET_${upper}_RUSTFLAGS=-C link-arg=-Wl,-z,max-page-size=16384"
done
cd "$here/core"
./prepare-librespot.sh
# shellcheck disable=SC2086 # a list of options
cargo build --release --locked --lib $targets
for abi in "$@"; do
    mkdir -p "$out/$abi"
    cp "target/$(target_of "$abi")/release/libspotifast_android.so" "$out/$abi/"
done
