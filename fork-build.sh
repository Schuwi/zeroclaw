#!/bin/sh
# Fork: build the pilot image on your own machine instead of waiting for CI.
#
#   git pull && ./fork-build.sh
#
# The Dockerfile keeps cargo's registry and target directory in BuildKit cache
# mounts, so only the first build is a full one; later builds recompile just
# the changed crates and relink. Output: ./zeroclaw-pilot.tar.zst — copy it to
# the server's ~/zeroclaw-pilot/ and tell Claude, or load it yourself with
#   zstd -dc zeroclaw-pilot.tar.zst | docker load
set -eu
cd "$(dirname "$0")"
flags=$(grep -m1 -o 'ARG ZEROCLAW_CARGO_FLAGS="[^"]*"' Dockerfile.debian | sed -E 's/^ARG ZEROCLAW_CARGO_FLAGS="//; s/"$//')
test -n "$flags"
short=$(git rev-parse --short=7 HEAD)
DOCKER_BUILDKIT=1 docker build --platform linux/amd64 -f Dockerfile.debian \
  --build-arg ZEROCLAW_CARGO_FLAGS="${flags},channel-signal" \
  --build-arg ZEROCLAW_BUILD_ID="$short" \
  -t ghcr.io/schuwi/zeroclaw:pilot -t "ghcr.io/schuwi/zeroclaw:pilot-$short" .
docker save ghcr.io/schuwi/zeroclaw:pilot | zstd -T0 -3 -f -o zeroclaw-pilot.tar.zst
echo "Done: $(pwd)/zeroclaw-pilot.tar.zst (commit $short)"
