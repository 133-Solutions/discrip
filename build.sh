#!/bin/sh
# Builds and tests in Docker against Debian 13; the binary lands in dist/discrip.
# Works from Git Bash on Windows. Cargo's files stay in Docker volumes.
set -eu
cd "$(dirname "$0")"
export MSYS_NO_PATHCONV=1
here=$(pwd -W 2>/dev/null || pwd)
docker build -q -t discrip-build - < deploy/Dockerfile
docker run --rm -v "$here:/src" -v discrip-target:/target -v discrip-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/target discrip-build sh -c '
    set -e
    cargo test --release
    cargo clippy --release -- -D warnings
    cargo build --release
    mkdir -p dist && cp /target/release/discrip dist/discrip'
