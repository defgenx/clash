#!/usr/bin/env bash
# Runs CI's checks on Linux in Docker. Code behind `cfg(target_os = "macos")`
# compiles out there, so a Mac's own clippy and tests cannot see it.
set -euo pipefail
cd "$(dirname "$0")/.."

docker build -q -t clash-linux-check - >/dev/null <<'DOCKERFILE'
FROM rust:latest
RUN apt-get update && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev build-essential libssl-dev libgtk-3-dev librsvg2-dev \
      libxdo-dev libayatana-appindicator3-dev nodejs git \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy rustfmt
DOCKERFILE

# Kept between runs, so without what only grows it: incremental state, debug info.
docker volume create clash-linux-check-target >/dev/null
docker run --rm \
  -v "$PWD":/src:ro \
  -v clash-linux-check-target:/target -e CARGO_TARGET_DIR=/target \
  -e CARGO_INCREMENTAL=0 -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_PROFILE_TEST_DEBUG=0 \
  clash-linux-check bash -euo pipefail -c '
    # The checkout without its build output, which can be larger than the disk.
    mkdir -p /w && tar -C /src --exclude=./target -cf - . | tar -C /w -xf - && cd /w
    git config --global user.email check@example.invalid
    git config --global user.name check
    cargo fmt --check
    cargo clippy -- -D warnings
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --all-targets
    node --test gui/tests/*.test.js
  '
echo "Linux checks passed."
