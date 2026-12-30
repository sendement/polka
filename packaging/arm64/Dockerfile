# Cross-compiling Polka for 64-bit ARM (aarch64) from an x86_64 machine;
# packaging/arm64/build.sh builds and runs it, and .devcontainer/ uses it too.
# Debian bookworm: the binaries need glibc 2.35, so they also run on
# Raspberry Pi OS, Ubuntu 22.04 and the like, not only on rolling distros.
# The arm64 libraries come in through Debian's multiarch; the x86_64 ones are
# there too, so a native build and `cargo test` work in here as well.
FROM debian:bookworm

ARG RUST_VERSION=stable

RUN dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl git file xz-utils zstd \
      build-essential pkg-config cmake clang libclang-dev \
      gcc-aarch64-linux-gnu g++-aarch64-linux-gnu libc6-dev-arm64-cross \
      qemu-user p7zip-full \
      libarchive-dev libzstd-dev liblzma-dev libudev-dev libasound2-dev libwayland-dev \
      libarchive-dev:arm64 libzstd-dev:arm64 liblzma-dev:arm64 libudev-dev:arm64 \
      libasound2-dev:arm64 libwayland-dev:arm64 \
 && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --profile minimal \
      --default-toolchain "$RUST_VERSION" --target aarch64-unknown-linux-gnu \
 && rustup component add clippy rustfmt \
 && chmod -R a+w "$RUSTUP_HOME" "$CARGO_HOME"

# Linker and C/C++ compilers for the ARM target (tree-sitter grammars, aws-lc,
# bzip2...); pkg-config looks only at the arm64 .pc files for it.
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER=qemu-aarch64 \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar \
    PKG_CONFIG_ALLOW_CROSS=1 \
    PKG_CONFIG_LIBDIR_aarch64_unknown_linux_gnu=/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig \
    AWS_LC_SYS_USE_SYSTEM=0
