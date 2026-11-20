#!/bin/sh
# %postun of the .rpm package (bundle.linux.rpm.postRemoveScript) — the
# counterpart of the .deb's postrm.sh. `$1` is the number of instances left
# installed: 0 = erase, 1 = upgrade. On an upgrade, this script belongs to the
# OLD package and runs after the new one's %post: nothing to do then, the new
# version's files are in place and its %post has refreshed the caches.
#
# On erase: the rpm bundler only declares files, not the directories that hold
# them (except the resource folder itself). rpm therefore leaves behind
# bundled-plugins/ (also created by %post), example-plugins/ and, as they are
# not empty when it gets to it, their parent. rmdir only removes empty
# directories. Plugins, settings and sessions live in each user's profile
# (~/.config/kroki-deskapp) and are kept, as with the .deb.

if [ "$1" = "0" ]; then
    rmdir "/usr/lib/Kroki Desk/bundled-plugins" "/usr/lib/Kroki Desk/example-plugins" \
        "/usr/lib/Kroki Desk" 2>/dev/null || true
    if command -v update-mime-database >/dev/null 2>&1; then
        update-mime-database /usr/share/mime >/dev/null 2>&1 || true
    fi
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database -q /usr/share/applications || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
    fi
fi

exit 0
