# Installation

Kroki Desk is distributed in the forms below. The portable binary remains the
main deliverable; the installers are **added** for those who want a proper
installation (applications menu, file associations, bundled plugins, clean
uninstall, in-place update).

| Form | Platform | File |
| --- | --- | --- |
| Portable binary | Windows 10/11 | `kroki_deskapp-<version>.exe` |
| MSI installer | Windows 10/11 | `kroki_deskapp-<version>.msi` |
| AppImage | Linux x86_64 | `kroki_deskapp-<version>-linux-x86_64-debian12.AppImage` |
| Debian/Ubuntu package | Debian 12+, Ubuntu 24.04+ and derivatives (Mint, Pop!_OS…) | `kroki_deskapp-<version>-linux-x86_64-debian12.deb` |
| RPM package | Fedora, openSUSE Tumbleweed and Leap 16, RHEL/AlmaLinux/Rocky 10 (EPEL) | `kroki_deskapp-<version>-linux-x86_64-debian12.rpm` |
| Arch Linux package | Arch and derivatives (EndeavourOS, Manjaro…) | `kroki_deskapp-<version>-linux-x86_64-debian12.pkg.tar.zst` |
| Bare Linux binary | Linux x86_64 with `libwebkit2gtk-4.1` | `kroki_deskapp-<version>-linux-x86_64-debian12` |

The `debian12` in every Linux name is where the binary was **built** (Debian 12,
for the oldest glibc floor), not a restriction: the `.rpm` and the Arch
package are made for their distributions.

Each user's **documents, settings and plugins** live in their
profile (`%APPDATA%\kroki-deskapp\` on Windows, `~/.config/kroki-deskapp/`
on Linux): they are shared across all forms and survive an
uninstall.

## Portable binaries

A single file, with no installation and no administrator rights: the frontend, the
JS/WASM engines and the PlantUML/ditaa jars are embedded.

- **Windows**: WebView2 Runtime required, preinstalled since Windows 10 2004.
- **AppImage**: GTK and WebKitGTK embedded, nothing to install —
  `chmod +x` then run.
- **Bare Linux binary**: lighter, but the machine must provide
  `libwebkit2gtk-4.1`.

The LaTeX plugin (`latex-doc`, `.tex` `.latex` documents and ` ```latex `
fences) is embedded in the binary and installed at each user's first launch,
under the same rules as the installers' bundled plugins (updated with the
binary, never reinstalled once removed). The others are added from the
Plugins dialog (see [plugins](../README.md#plugins)).

## Windows installer (MSI)

The installation is **per-machine** (`Program Files`), so elevation is requested.
A single customization page: the choice of bundled plugins.

### Bundled plugins

The MSI embeds the plugins of the [bundling
strategy](building.md#plugins-bundled-in-the-installers); the page
lets you check the ones to install. With the default strategy:

| Property | Plugin | Provides | Checked |
| --- | --- | --- | --- |
| `PLUGIN_LATEX_DOC` | `latex-doc` | `.tex` `.latex`, ` ```latex ` fences | yes |
| `PLUGIN_CSV_TABLES` | `csv-tables` | `.csv` | no |
| `PLUGIN_BARCHART` | `barchart` | ` ```barchart ` fences | no |
| `PLUGIN_INI_HIGHLIGHT` | `ini-highlight` | ` ```ini ` highlighting | no |

The last three are the teaching examples from the [plugin protocol
specification](plugin-protocol.md): embedded so they can be installed
offline, not to be installed by default.

Checked plugins are installed at each user's **first launch**
(the plugins folder is in their profile) and are updated along with the
application. Three rules:

- a newer version installed by hand is never replaced by an
  older one;
- a plugin removed from the Plugins dialog is not reinstalled;
- unchecking a plugin does not uninstall one that is already in place —
  removal is done from the application.

### File associations

They have no page. Only those of the formats served by a plugin
depend on the corresponding checkbox.

| Extensions | Effect | Installed if |
| --- | --- | --- |
| `.kdws` `.kdext` | double-click → Kroki Desk | always |
| `.md` `.markdown` `.mdown` `.mkd` `.txt` `.html` `.htm` | "Open with" | always |
| a plugin's extensions (`.tex` `.latex`, `.csv`…) | double-click → Kroki Desk | plugin checked |

Installing a plugin means choosing Kroki Desk for its formats: the installer
claims them as the default application. Windows still has the last word —
a format for which you have already chosen an application keeps it, Kroki
Desk only appears as a suggestion. Shared native formats (Markdown,
text, HTML) are never claimed: Kroki Desk is only added to "Open
with", without touching your default applications.

Each format has its own icon in the Explorer — session, plugin, Markdown,
text, HTML, and the formats of the plugins (TeX for `.tex`/`.latex`, a
generic document icon for a plugin that ships none). Windows shows the icon
of a file's **default** application: a Markdown, text or HTML file only gets
Kroki Desk's icon once you choose Kroki Desk to open that format by default.
If the Explorer still shows the previous icons right after installing, it is
its icon cache: signing out and back in refreshes it.

### Installer language

The MSI is a single file in nine languages — English, German, Spanish,
French, Italian, Japanese, Korean, Brazilian Portuguese and Simplified
Chinese: it opens in the Windows display language, English otherwise. Windows
matches the exact language variant, so a Windows in another variant (Mexican
Spanish, European Portuguese…) may get English. To force one:

```
msiexec /i kroki_deskapp.msi ProductLanguage=1033    # English
msiexec /i kroki_deskapp.msi ProductLanguage=1031    # German
msiexec /i kroki_deskapp.msi ProductLanguage=3082    # Spanish
msiexec /i kroki_deskapp.msi ProductLanguage=1036    # French
msiexec /i kroki_deskapp.msi ProductLanguage=1040    # Italian
msiexec /i kroki_deskapp.msi ProductLanguage=1041    # Japanese
msiexec /i kroki_deskapp.msi ProductLanguage=1042    # Korean
msiexec /i kroki_deskapp.msi ProductLanguage=1046    # Brazilian Portuguese
msiexec /i kroki_deskapp.msi ProductLanguage=2052    # Simplified Chinese
```

The installer's language is independent from the application's: Kroki Desk
picks its own at launch (Settings → Language).

### Launching by name

The MSI registers the application in *App Paths*: `start "" kroki_deskapp …`
(cmd), `Start-Process kroki_deskapp` (PowerShell) and Win+R find it without
modifying the PATH. Bash and `CreateProcess` do not read this key.

### Silent installation

The page's choices are passed as public properties:

```
msiexec /i kroki_deskapp.msi /qn PLUGIN_CSV_TABLES=1 PLUGIN_LATEX_DOC=""
```

installs the CSV plugin — and the `.csv` association with it — without the
LaTeX plugin or its associations.

## Linux packages (.deb, .rpm, Arch)

Three packages with **the same content** — same binary, same plugins, same
associations and icons — each installed by the distribution's own package
manager, which resolves the dependencies (WebKitGTK…) from its repositories:

```bash
# Debian, Ubuntu and derivatives — apt, not dpkg -i (which resolves nothing)
sudo apt install ./kroki_deskapp-<version>-linux-x86_64-debian12.deb
sudo apt remove kroki-desk                     # uninstall

# Fedora
sudo dnf install ./kroki_deskapp-<version>-linux-x86_64-debian12.rpm
sudo dnf remove kroki-desk

# RHEL / AlmaLinux / Rocky 10: WebKitGTK 4.1 comes from EPEL
sudo dnf install epel-release && sudo crb enable
sudo dnf install ./kroki_deskapp-<version>-linux-x86_64-debian12.rpm

# openSUSE Tumbleweed / Leap 16 (the package is not signed)
sudo zypper install --allow-unsigned-rpm ./kroki_deskapp-<version>-linux-x86_64-debian12.rpm
sudo zypper remove kroki-desk

# Arch and derivatives
sudo pacman -U kroki_deskapp-<version>-linux-x86_64-debian12.pkg.tar.zst
sudo pacman -R kroki-desk
```

Each puts the application in `/usr/bin` (so it can be launched as
`kroki_deskapp`), registers it in the applications menu (name translated in
the nine languages of the interface) and associates the file types. The
dependencies are read from the binary at build time — every library it links,
and the minimum glibc it needs — so the package manager refuses a system that could not run
it instead of installing an application that crashes at launch. Every
current release of the distributions above qualifies; older ones (Ubuntu
22.04, RHEL 9…) are not targeted. Installing a newer version over the
previous one is a regular upgrade.

### Bundled plugins

The packages embed the same plugins as the MSI, but a Linux package has no
interface to let you choose. Those the strategy checks are
installed at each user's first launch (with the default
strategy: `latex-doc`), the others are only **dropped alongside**.

Plugins dropped alongside are installed from the Plugins dialog (the "Add a
plugin…" button, « Ajouter un plugin… »), pointing to `/usr/lib/Kroki Desk/example-plugins/`. The
update rules are those of the MSI.

### File associations

Kroki Desk is added to "Open with" for `.md` `.markdown` `.mdown` `.mkd`
`.html` `.htm` and for the formats of installed plugins that have a
standard MIME type (`.tex` `.latex`), without displacing your default applications. For
`.kdws`, `.kdext` and the formats specific to an installed plugin, it is the only
declared candidate: double-clicking opens it directly. Nothing is forced —
on Linux, the default application is a user choice
(`~/.config/mimeapps.list`) that a package should not write.

`.kdws`, `.kdext` and the formats specific to an installed plugin get their
own icon in the file manager (hicolor theme). Formats with a standard MIME
type (Markdown, HTML, `.tex`…) keep the icon of your desktop theme: the
package does not own those types.

The MIME database, the applications index and the icon cache are refreshed by
the distribution's own mechanism (dpkg triggers, rpm file triggers, pacman
hooks) — backed up by the packages' scripts on Debian and RPM distributions.
Uninstalling removes everything the package laid down and refreshes them
again; your settings, sessions and plugins stay in your profile.

Two differences from the MSI, by design:

- **`.txt` is not associated.** Linux has no per-extension association:
  `.txt` *is* `text/plain`, and declaring it would make Kroki Desk appear in the
  "Open with" of every text file (`.py`, `.conf`, `.log`…), which it cannot
  open. A `.txt` can still be opened by drag-and-drop or through the application's
  file picker.
- **The formats of a plugin that is not installed are not associated** (`.csv` with the
  default strategy): the plugin that reads them is not there.
