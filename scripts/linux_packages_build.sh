#!/usr/bin/env bash
# Builds the installed Linux packages (.deb and/or .rpm) via the Tauri
# bundler. Designed to run in the scripts/Dockerfile.linux container:
#   docker run --rm -v ${PWD}:/app -v kroki_target:/target -v kroki_cargo:/usr/local/cargo/registry \
#     kroki-linux-build bash /app/scripts/linux_packages_build.sh [deb] [rpm]
#
# Mere container wrapper around the xtask (`cargo build-deb` / `build-rpm` /
# `build-linux-packages`, see .cargo/config.toml): targets the /target volume.
# All the logic (tauri-cli bootstrap, copying the .kdext into
# src-tauri/bundled-plugins/, config overlay, dependencies read from the
# binary, publication into dist/ — versioned package + unversioned file)
# lives in xtask/src/main.rs. No argument = both formats, one compilation.
#
# Unlike the AppImage, no external tool is downloaded: the bundlers assemble
# the archives themselves. No ~/.cache volume to mount. The Arch package is
# derived from the .deb afterwards, in an Arch container
# (scripts/linux_pacman_build.sh).
set -eu

export CARGO_TARGET_DIR=/target

cd /app
case "$*" in
    deb) cargo build-deb ;;
    rpm) cargo build-rpm ;;
    "" | "deb rpm" | "rpm deb") cargo build-linux-packages ;;
    *) echo "linux_packages_build: expected deb and/or rpm, got: $*" >&2; exit 2 ;;
esac

echo "== Linux packages available in dist/ (versioned + unversioned twin) =="
