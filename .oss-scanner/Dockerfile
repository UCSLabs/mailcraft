# Scanner image for Anthropic's OSS Scanner (https://red.anthropic.com/oss-scanner/). The audit runs offline, so this
# fetches every crate and builds the workspace, its tests and the fuzz targets; threat_model.md says how to run them.

# The toolchain CI pins (.github/workflows/ci.yml); nightly only for the fuzz targets.
FROM rust:1.98.1-bookworm
ENV DEBIAN_FRONTEND=noninteractive
# The window's libraries (winit, rfd), as CI installs them.
RUN sed -i 's|http://deb.debian.org|https://deb.debian.org|g' /etc/apt/sources.list.d/debian.sources \
    && apt-get update && apt-get install -y --no-install-recommends \
      libxkbcommon-dev libwayland-dev libgtk-3-dev pkg-config clang \
    && rm -rf /var/lib/apt/lists/*
RUN rustup toolchain install nightly --profile minimal && cargo install cargo-fuzz@0.13.2 --locked

# scanner contract: the checkout lives inside the image, at /src
COPY . /src
WORKDIR /src

ARG CARGO_BUILD_JOBS=8

RUN cargo fetch && (cd fuzz && cargo fetch)

# A step that fails fails the build, and primary_contact gets the log.
RUN cargo build --workspace \
    && cargo test --workspace --no-run \
    && cargo +nightly fuzz build --target x86_64-unknown-linux-gnu

RUN timeout 1800 cargo test --workspace || echo "WARNING: cargo test reported failures"

ENV CARGO_NET_OFFLINE=true
