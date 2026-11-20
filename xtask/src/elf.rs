//! Shared-library dependencies of the built binary, for the Linux packages.
//!
//! Neither bundler computes them: the `.deb` gets `libwebkit2gtk-4.1-0` and
//! `libgtk-3-0` from tauri-cli and the `.rpm` their two sonames, nothing more —
//! no glibc floor, none of the other libraries the binary links (fontconfig,
//! libsoup, dbus…). `rpmbuild` and `dpkg-shlibdeps` would read them from the
//! ELF; the Tauri bundlers do not call them, so the xtask does it here, on the
//! binary that is about to be packaged:
//!
//! - **.rpm**: one `<soname>()(64bit)` per `DT_NEEDED` entry, plus, per library,
//!   its highest symbol version (`libc.so.6(GLIBC_2.35)(64bit)`) — the
//!   capabilities the distributions' glibc, libgcc… packages provide, whatever
//!   their package names (Fedora and openSUSE name them differently). This is
//!   what rpmbuild's find-requires writes, minus the lower versions, implied.
//! - **.deb**: the glibc floor alone (`libc6 (>= 2.35)`); the other libraries
//!   come with libwebkit2gtk-4.1-0, which tauri-cli already declares.
//!
//! Read through `readelf` (binutils, in the build image): the data is two
//! small tables, not worth an ELF parser crate.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use crate::die;

/// What the binary asks of the dynamic linker.
#[derive(Debug, Default, PartialEq)]
pub struct Needs {
    /// `DT_NEEDED`, in the binary's order.
    pub libraries: Vec<String>,
    /// Highest symbol version required per library (`libc.so.6` → `GLIBC_2.35`).
    pub versions: BTreeMap<String, String>,
}

/// Runs `readelf` on `binary`.
pub fn read(binary: &Path, cmd: &str) -> Needs {
    let out = Command::new("readelf")
        .args(["--wide", "--dynamic", "--version-info"])
        .arg(binary)
        .output()
        .unwrap_or_else(|e| die(&format!("{cmd}: cannot run readelf (binutils): {e}")));
    if !out.status.success() {
        die(&format!(
            "{cmd}: readelf failed on {}: {}",
            binary.display(),
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let needs = parse(&String::from_utf8_lossy(&out.stdout));
    if needs.libraries.is_empty() {
        die(&format!(
            "{cmd}: no DT_NEEDED entry read from {} — not a dynamic ELF?",
            binary.display()
        ));
    }
    needs
}

/// Parses `readelf --wide --dynamic --version-info`. Two blocks matter:
///
/// ```text
///  0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]
/// Version needs section '.gnu.version_r' contains 2 entries:
///   000000: Version: 1  File: libc.so.6  Cnt: 2
///   0x0010:   Name: GLIBC_2.35  Flags: none  Version: 3
/// ```
///
/// The `Name:` lines are only read inside the "Version needs" section: the
/// definitions section (absent from an executable, present in a library) has
/// some too, which are not requirements.
pub fn parse(text: &str) -> Needs {
    let mut needs = Needs::default();
    let mut in_needs = false;
    let mut file: Option<String> = None;
    for line in text.lines() {
        if let Some(rest) = line.split("Shared library: [").nth(1) {
            if line.contains("(NEEDED)") {
                if let Some(lib) = rest.split(']').next() {
                    needs.libraries.push(lib.to_string());
                }
            }
            continue;
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("Version ") && trimmed.contains(" section ") {
            in_needs = trimmed.starts_with("Version needs section");
            file = None;
            continue;
        }
        if !in_needs {
            continue;
        }
        if let Some(rest) = line.split("File: ").nth(1) {
            file = rest.split_whitespace().next().map(str::to_string);
        } else if let (Some(f), Some(rest)) = (&file, line.split("Name: ").nth(1)) {
            let Some(version) = rest.split_whitespace().next() else {
                continue;
            };
            let higher = needs
                .versions
                .get(f)
                .is_none_or(|cur| version_key(version) > version_key(cur));
            if higher {
                needs.versions.insert(f.clone(), version.to_string());
            }
        }
    }
    needs
}

/// `GLIBC_2.2.5` → `[2, 2, 5]`, `LIBDBUS_1_3` → `[1, 3]`: the digit runs,
/// compared numerically (lexically, 2.4 would beat 2.35).
fn version_key(v: &str) -> Vec<u64> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse().ok())
        .collect()
}

/// glibc floor: the highest `GLIBC_x.y` among the libraries glibc provides
/// (`libc.so.6`, `libm.so.6`…), as `x.y`.
pub fn glibc_floor(needs: &Needs) -> Option<String> {
    needs
        .versions
        .values()
        .filter_map(|v| v.strip_prefix("GLIBC_"))
        .max_by_key(|v| version_key(v))
        .map(str::to_string)
}

/// rpm `Requires:` of the binary (see the module header).
pub fn rpm_requires(needs: &Needs) -> Vec<String> {
    let suffix = if cfg!(target_pointer_width = "64") {
        "(64bit)"
    } else {
        ""
    };
    let mut out: Vec<String> = needs
        .libraries
        .iter()
        .map(|lib| format!("{lib}(){suffix}"))
        .collect();
    out.extend(
        needs
            .versions
            .iter()
            .map(|(lib, v)| format!("{lib}({v}){suffix}")),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Excerpt of `readelf --wide --dynamic --version-info` on the 3.31.0 Linux
    /// binary (bookworm), plus a definitions section to ignore.
    const SAMPLE: &str = "
Dynamic section at offset 0x1c3e8d8 contains 37 entries:
  Tag        Type                         Name/Value
 0x0000000000000001 (NEEDED)             Shared library: [libwebkit2gtk-4.1.so.0]
 0x0000000000000001 (NEEDED)             Shared library: [libgcc_s.so.1]
 0x0000000000000001 (NEEDED)             Shared library: [libm.so.6]
 0x0000000000000001 (NEEDED)             Shared library: [libc.so.6]
 0x000000000000000e (SONAME)             Library soname: [ignored.so]

Version definition section '.gnu.version_d' contains 1 entry:
  000000: Rev: 1  Flags: BASE  Index: 1  Cnt: 1  Name: GLIBC_9.99

Version needs section '.gnu.version_r' contains 3 entries:
 Addr: 0x0000000000000f60  Offset: 0x000f60  Link: 7 (.dynstr)
  000000: Version: 1  File: libgcc_s.so.1  Cnt: 2
  0x0010:   Name: GCC_4.2.0  Flags: none  Version: 9
  0x0020:   Name: GCC_3.0  Flags: none  Version: 8
  0x0030: Version: 1  File: libm.so.6  Cnt: 2
  0x0040:   Name: GLIBC_2.35  Flags: none  Version: 7
  0x0050:   Name: GLIBC_2.29  Flags: none  Version: 6
  0x0060: Version: 1  File: libc.so.6  Cnt: 3
  0x0070:   Name: GLIBC_2.4  Flags: none  Version: 5
  0x0080:   Name: GLIBC_2.34  Flags: none  Version: 4
  0x0090:   Name: GLIBC_2.2.5  Flags: none  Version: 3
";

    #[test]
    fn bibliotheques_et_versions() {
        let n = parse(SAMPLE);
        assert_eq!(
            n.libraries,
            [
                "libwebkit2gtk-4.1.so.0",
                "libgcc_s.so.1",
                "libm.so.6",
                "libc.so.6"
            ]
        );
        assert_eq!(n.versions["libgcc_s.so.1"], "GCC_4.2.0");
        assert_eq!(n.versions["libm.so.6"], "GLIBC_2.35");
        // 2.34 > 2.4: numeric comparison, not lexical.
        assert_eq!(n.versions["libc.so.6"], "GLIBC_2.34");
        assert_eq!(n.versions.len(), 3, "the definitions section is ignored");
        assert_eq!(glibc_floor(&n).as_deref(), Some("2.35"));
    }

    #[test]
    fn requires_rpm() {
        let r = rpm_requires(&parse(SAMPLE));
        let s = if cfg!(target_pointer_width = "64") {
            "(64bit)"
        } else {
            ""
        };
        assert!(r.contains(&format!("libwebkit2gtk-4.1.so.0(){s}")));
        assert!(r.contains(&format!("libc.so.6(GLIBC_2.34){s}")));
        assert!(r.contains(&format!("libm.so.6(GLIBC_2.35){s}")));
        assert_eq!(r.len(), 4 + 3);
    }
}
