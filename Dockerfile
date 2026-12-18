# The machine Spotifast's Linux checks run on, for any Takt worker: the
# same packages CI installs on ubuntu-latest, the toolchain
# rust-toolchain.toml pins, and cargo-xwin with its Windows SDK for the
# Windows clippy. It builds and tests Spotifast; it is not a way to run it.
# Ubuntu 26.04 rather than CI's 24.04: the MSVC headers cargo-xwin fetches
# need Clang 19 or newer, and 24.04 has 18.
FROM ubuntu:26.04

ENV DEBIAN_FRONTEND=noninteractive
# GUI, audio and MilkDrop build dependencies (as .github/workflows/ci.yml),
# a C++ compiler and libclang for projectM and the PipeWire bindings,
# Ninja, bison and flex for the Windows projectM build cargo-xwin drives
# with CMake, dbus-run-session for the launcher test, and Ruby for the docs
# site.
RUN apt-get update && apt-get install -y --no-install-recommends \
        bison build-essential ca-certificates clang cmake curl dbus flex git \
        libasound2-dev libclang-dev libgl1-mesa-dev libpipewire-0.3-dev \
        libwayland-dev libxkbcommon-dev lld llvm ninja-build pkg-config python3 \
        ruby-full \
    && rm -rf /var/lib/apt/lists/* \
    && ln -s "$(readlink -f /usr/bin/clang)" /usr/local/bin/clang-cl
# cargo-xwin compiles C and C++ for Windows with clang-cl, which Ubuntu's
# clang package doesn't name; clang called by that name is clang-cl.

ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH
# The toolchain rust-toolchain.toml pins, as the default, so cargo works
# outside the checkout too (cargo install below).
COPY rust-toolchain.toml /tmp/rust-toolchain.toml
RUN toolchain=$(sed -n 's/^channel = "\(.*\)"/\1/p' /tmp/rust-toolchain.toml) \
    && curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain "$toolchain" \
            --component rustfmt,clippy --target x86_64-pc-windows-msvc \
    && rm /tmp/rust-toolchain.toml

# Windows clippy without Windows: cargo-xwin and the MSVC CRT and SDK it
# downloads, fetched once here instead of in each job.
ENV XWIN_ACCEPT_LICENSE=1 XWIN_CACHE_DIR=/usr/local/xwin
RUN cargo install --locked cargo-xwin \
    && mkdir -p /tmp/probe/src && cd /tmp/probe \
    && printf '[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2024"\n' > Cargo.toml \
    && echo 'fn main() {}' > src/main.rs \
    && cargo xwin build --target x86_64-pc-windows-msvc \
    && rm -rf /tmp/probe \
    && chmod -R a+rwX /usr/local/cargo /usr/local/xwin
