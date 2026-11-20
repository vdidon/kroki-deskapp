#!/bin/sh
# %post of the .rpm package (bundle.linux.rpm.postInstallScript) — the
# counterpart of the .deb's postinst.sh, rewritten because the two package
# managers do not call their scripts the same way: rpm passes the number of
# instances of the package left installed after the transaction (1 = install,
# 2 = upgrade), dpkg a verb ("configure"). Both cases need the same work here.
#
# Creates the shipped-plugins folder, which only exists if one of them is
# checked in the bundling strategy: its mere presence, even empty, tells the
# application that an installer made a choice (plugins::seed_bundled) — without
# it, the application would install the plugin embedded in the binary at first
# launch. The rpm bundler cannot declare an empty directory, hence this line.
#
# Then refreshes the MIME database, the applications index and the icon
# cache. Fedora and openSUSE already do it through the file triggers of
# shared-mime-info, desktop-file-utils and the icon theme — the same
# redundancy as the dpkg triggers on the .deb side, and the same guards: those
# packages are only recommended, and a cache that was not regenerated is no
# reason to fail the transaction.

mkdir -p "/usr/lib/Kroki Desk/bundled-plugins"
if command -v update-mime-database >/dev/null 2>&1; then
    update-mime-database /usr/share/mime >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi

exit 0
