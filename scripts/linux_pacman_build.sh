#!/usr/bin/env bash
# Builds the Arch Linux package (.pkg.tar.zst) from the .deb already in dist/.
# Runs in the official archlinux:base-devel image (makepkg, pacman, binutils),
# not in kroki-linux-build: makepkg is Arch's tool, and `pacman -F` must query
# the CURRENT Arch repositories to name the dependencies.
#
#   docker run --rm -v ${PWD}:/app \
#     -e DEB=/app/dist/kroki_deskapp-<version>-linux-x86_64-debian12.deb \
#     archlinux:base-devel bash /app/scripts/linux_pacman_build.sh
#
# Steps: read the binary's DT_NEEDED from the .deb, map each library to the
# package that owns it (`pacman -F`, files database synced first), then
# makepkg with src-tauri/linux/PKGBUILD as an unprivileged user (makepkg
# refuses root). Published into dist/ under the .deb's name with the
# .pkg.tar.zst extension — same distro tag (the binary's, debian12), so that
# the update check finds it with the same pattern as the other Linux
# artifacts — plus the unversioned twin (hardlink, copy as a fallback: Docker
# Desktop mounts have no hardlinks).
set -euo pipefail

: "${DEB:?DEB=/app/dist/<package>.deb}"
deb_name=$(basename "$DEB")
if [[ ! "$deb_name" =~ ^kroki_deskapp-([0-9][0-9.]*)-(linux-.+)\.deb$ ]]; then
    echo "linux_pacman_build: unexpected .deb name: $deb_name" >&2
    exit 1
fi
version=${BASH_REMATCH[1]}
suffix=${BASH_REMATCH[2]}

echo "== Syncing the pacman files database =="
pacman -Fy --noconfirm >/dev/null

work=$(mktemp -d)
mkdir "$work/root"
bsdtar -xOf "$DEB" 'data.tar.*' | bsdtar -xf - -C "$work/root" usr/bin/kroki_deskapp

echo "== Resolving the binary's libraries to Arch packages =="
deps=()
while read -r lib; do
    [ -n "$lib" ] || continue
    owner=$(pacman -Fq "usr/lib/$lib" | head -n1)
    if [ -z "$owner" ]; then
        echo "linux_pacman_build: no Arch package provides usr/lib/$lib" >&2
        exit 1
    fi
    owner=${owner#*/}
    echo "   $lib -> $owner"
    deps+=("$owner")
done < <(readelf --wide --dynamic "$work/root/usr/bin/kroki_deskapp" \
    | sed -n 's/.*(NEEDED).*Shared library: \[\(.*\)\].*/\1/p')
depends=$(printf '%s\n' "${deps[@]}" | sort -u | tr '\n' ' ')

id builder >/dev/null 2>&1 || useradd -m builder
cp "$DEB" /app/src-tauri/linux/PKGBUILD "$work/"
mkdir "$work/out"
chown -R builder "$work"

echo "== makepkg (depends: $depends) =="
cd "$work"
runuser -u builder -- env KD_PKGVER="$version" KD_DEB="$deb_name" KD_DEPENDS="$depends" \
    PKGDEST="$work/out" makepkg --nodeps --force --noconfirm

built=$(ls "$work"/out/kroki-desk-"$version"-*.pkg.tar.zst)
versioned="/app/dist/kroki_deskapp-$version-$suffix.pkg.tar.zst"
twin="/app/dist/kroki_deskapp-$suffix.pkg.tar.zst"
rm -f "$versioned" "$twin"
cp "$built" "$versioned"
ln "$versioned" "$twin" 2>/dev/null || cp "$versioned" "$twin"
echo "== Arch package available: dist/$(basename "$versioned") (versioned + twin) =="
