#!/bin/bash
# Verify the files the operator actually receives, including Compose interpolation.
set -euo pipefail
bundle=$1
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar -tzf "$bundle" > "$work/members"
for member in README.md RELEASE-NOTES.md LICENSE THIRD_PARTY.md driver-config.json \
              compose.yaml .env.example sources/rust-example.tar.gz notices/rust-toolchain.tar; do
  grep -Fxq "$member" "$work/members"
done
for member in compose.yaml .env.example driver-config.json; do
  tar -xOzf "$bundle" "$member" > "$work/$member"
done
python3 -m json.tool "$work/driver-config.json" > /dev/null
COMPOSE_PROJECT_NAME=bundle-check DRIVER_IMAGE=rust-example:ci \
  VIDEOIPATH_NODE_ID=afe3cf0d-d906-4a89-a495-5f6a989a16c1 VIDEOIPATH_TOKEN=synthetic \
  docker compose --env-file "$work/.env.example" -f "$work/compose.yaml" config --quiet
