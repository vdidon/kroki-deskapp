#!/usr/bin/env bash
# Installation test of a Linux package on a real distribution: installs it
# with the distribution's own package manager (dependencies resolved from its
# repositories, scripts and triggers run), checks what an installation must
# provide — the same promises as the MSI — then uninstalls it and checks that
# nothing is left. Runs as root in a stock distribution image:
#
#   docker run --rm -v ${PWD}:/app -e PKG=/app/dist/<package> fedora:latest \
#     bash /app/scripts/linux_install_test.sh
#
# build_dist.py --test-install runs it over a matrix of current distributions
# (see INSTALL_MATRIX there). Supported managers: apt (.deb), dnf and zypper
# (.rpm), pacman (.pkg.tar.zst). On Enterprise Linux (RHEL, AlmaLinux,
# Rocky), WebKitGTK 4.1 is only in EPEL: the script enables it, as a user
# would have to.
#
# Not tested here: the rendering itself (scripts/linux_runtime_run.sh, on
# the binary) and the first-launch plugin seeding (application code, the same
# on every format).
set -euo pipefail

: "${PKG:?PKG=/app/dist/<package>}"
# Prefixed: /etc/os-release, sourced below, defines NAME, ID, VERSION… and
# would overwrite a plain NAME (uninstall then targeted "Debian GNU/Linux").
KD_PACKAGE=kroki-desk
LIB="/usr/lib/Kroki Desk"
failures=0

ok()   { echo "   ok    $*"; }
fail() { echo "   FAIL  $*"; failures=$((failures + 1)); }
step() { echo "== $* =="; }

# shellcheck disable=SC1091
. /etc/os-release
step "$PRETTY_NAME — $(basename "$PKG")"

case "$PKG" in
    *.deb) format=deb ;;
    *.rpm) format=rpm ;;
    *.pkg.tar.zst) format=pacman ;;
    *) echo "unknown package type: $PKG" >&2; exit 2 ;;
esac

# Weak dependencies (Recommends: shared-mime-info, desktop-file-utils,
# xdg-utils) are forced on: a desktop installation has them, and every
# manager installs them by default — but container images turn that off to
# stay small (Fedora: install_weak_deps=False, openSUSE: onlyRequires).
install_pkg() {
    case "$format" in
        deb)
            export DEBIAN_FRONTEND=noninteractive
            apt-get update -qq
            # A path starting with ./ or / is what makes apt read a file.
            apt-get install -y -qq -o APT::Install-Recommends=true "$PKG" >/dev/null
            ;;
        rpm)
            if command -v dnf >/dev/null 2>&1; then
                case " ${ID_LIKE:-} $ID " in
                    *" rhel "*|*" centos "*)
                        dnf install -y -q epel-release >/dev/null
                        # EPEL packages may need CodeReady Builder.
                        if command -v crb >/dev/null 2>&1; then crb enable >/dev/null; fi
                        ;;
                esac
                dnf install -y -q --setopt=install_weak_deps=True "$PKG" >/dev/null
            else
                zypper --non-interactive --quiet install --recommends --allow-unsigned-rpm "$PKG" >/dev/null
            fi
            ;;
        pacman)
            pacman -Syu --noconfirm --needed >/dev/null
            pacman -U --noconfirm "$PKG" >/dev/null
            ;;
    esac
}

remove_pkg() {
    case "$format" in
        deb) apt-get remove -y -qq "$KD_PACKAGE" >/dev/null ;;
        rpm)
            if command -v dnf >/dev/null 2>&1; then
                dnf remove -y -q "$KD_PACKAGE" >/dev/null
            else
                zypper --non-interactive --quiet remove "$KD_PACKAGE" >/dev/null
            fi
            ;;
        pacman) pacman -R --noconfirm "$KD_PACKAGE" >/dev/null ;;
    esac
}

step "Install (dependencies from the distribution's repositories)"
install_pkg
ok "installed"

step "Checks"
bin=/usr/bin/kroki_deskapp
[ -x "$bin" ] && ok "$bin" || fail "$bin missing"

missing=$(ldd "$bin" 2>&1 | grep 'not found' || true)
[ -z "$missing" ] && ok "every library resolved (ldd)" || fail "unresolved libraries: $missing"

marker=$(cat "$LIB/package-format" 2>/dev/null || true)
[ "$marker" = "$format" ] && ok "package-format = $format" \
    || fail "package-format = '$marker', expected '$format' (update check offers the wrong file)"

[ -d "$LIB/bundled-plugins" ] && ok "bundled-plugins/: $(ls "$LIB/bundled-plugins" | tr '\n' ' ')" \
    || fail "$LIB/bundled-plugins missing (first launch would seed the embedded latex-doc instead)"

desktop=$(grep -l '^Exec=kroki_deskapp %F' /usr/share/applications/*.desktop 2>/dev/null | head -n1 || true)
[ -n "$desktop" ] && ok "menu entry $desktop (Exec … %F)" || fail "no .desktop with 'Exec=kroki_deskapp %F'"

[ -f /usr/share/mime/packages/kroki-desk.xml ] && ok "shared-mime-info package" \
    || fail "/usr/share/mime/packages/kroki-desk.xml missing"
if grep -q 'application/x-kroki-desk-session:\*\.kdws' /usr/share/mime/globs2 2>/dev/null; then
    ok "MIME database knows *.kdws (cache refreshed)"
else
    fail "*.kdws not in /usr/share/mime/globs2 (MIME cache not refreshed, or shared-mime-info absent)"
fi
if grep -q '^application/x-kroki-desk-session=' /usr/share/applications/mimeinfo.cache 2>/dev/null; then
    ok "applications index maps the session type to Kroki Desk"
else
    fail "application/x-kroki-desk-session absent from mimeinfo.cache (no double-click handler)"
fi
icon=/usr/share/icons/hicolor/48x48/mimetypes/application-x-kroki-desk-session.png
[ -f "$icon" ] && ok "file-type icons (hicolor)" || fail "$icon missing"

step "Uninstall"
# A failing uninstall is a result to report, not a reason to stop: the checks
# below say what it left behind.
remove_pkg && ok "uninstalled ($KD_PACKAGE)" || fail "uninstall of $KD_PACKAGE failed"
[ ! -e "$bin" ] && ok "binary removed" || fail "$bin still present"
[ ! -e "$LIB" ] && ok "$LIB removed" || fail "$LIB left behind: $(find "$LIB" | head -n5 | tr '\n' ' ')"
[ ! -e /usr/share/mime/packages/kroki-desk.xml ] && ok "MIME package removed" || fail "MIME package left"
if grep -q 'kroki-desk' /usr/share/mime/globs2 2>/dev/null; then
    fail "MIME database still lists Kroki Desk types"
else
    ok "MIME database cleaned"
fi

if [ "$failures" -eq 0 ]; then
    step "OK — $PRETTY_NAME"
else
    step "$failures FAILURE(S) — $PRETTY_NAME"
    exit 1
fi
