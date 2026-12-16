#!/bin/sh
# Builds and tests in Docker against Debian 13. The binary and the Debian
# package land in dist/. "./build.sh e2e" also rips made-up DVDs (minutes).
# Works from Git Bash on Windows. Cargo's files stay in Docker volumes.
set -eu
cd "$(dirname "$0")"
export MSYS_NO_PATHCONV=1
here=$(pwd -W 2>/dev/null || pwd)
docker build -q -t discrip-build - < deploy/Dockerfile
docker run --rm -v "$here:/src" -v discrip-target:/target -v discrip-cargo:/usr/local/cargo/registry \
  -e CARGO_TARGET_DIR=/target discrip-build sh -c '
    set -e
    cargo test --release --locked
    cargo clippy --release --locked -- -D warnings
    cargo build --release --locked
    mkdir -p dist && rm -f dist/* && cp /target/release/discrip dist/
    cargo deb --no-build -o dist/
    [ "$1" != e2e ] || bash tests/e2e.sh' sh "${1:-}"
