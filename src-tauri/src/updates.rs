//! Update check: compares the current version to the latest release published
//! on GitHub. **Notification only** — the application downloads and installs
//! nothing itself: it offers two links, opened in the browser, the release file
//! that matches this installation (`Format`) and the release page (release
//! notes).
//!
//! The only network call the application makes on its own: can be disabled in
//! the Settings (« Réglages », `SettingsData::update_check`), at most once a
//! day, and silent on failure (filtered network, GitHub API quota reached).
//!
//! The automatic check is driven from here, not by the windows: a thread
//! started at launch wakes up every hour for the lifetime of the process —
//! users who never restart the application must still be told. The hour is a
//! wake-up, not the interval: the day is measured on the wall clock against
//! `update_checked_at`, so a machine left asleep checks at its first wake-up
//! past the day instead of a monotonic timer drifting by the time asleep.

use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::commands;
use crate::kroki::KrokiState;
use crate::plugins::{self, version_less};
use crate::state::SettingsState;

/// Public repository, single source: the `repository` field of `Cargo.toml`.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Minimum delay between two automatic checks.
const AUTO_INTERVAL_SECS: u64 = 24 * 3600;
/// Wake-up period of the automatic check thread.
const AUTO_WAKE: Duration = Duration::from_secs(3600);

/// Update found by the automatic check and not shown yet. Held here rather
/// than carried by the `update-available` event, a mere signal: the check
/// may finish before the window has registered its listener (it starts with
/// the process), and above all it lands at any hour — the notice must wait
/// for a window the user is looking at (`take_pending_update`, called on
/// focus), otherwise its toast would expire in a background window.
static PENDING: Mutex<Option<UpdateInfo>> = Mutex::new(None);

#[derive(Clone, Serialize)]
pub struct UpdateInfo {
    pub current: &'static str,
    pub latest: String,
    pub newer: bool,
    /// Page of the latest release (built by us, not read from the response).
    pub release_url: String,
    /// Release file suited to this installation; failing that (format not
    /// published, file forgotten at upload), the release page.
    pub download_url: String,
    /// Name of that file, `None` if `download_url` is the release page.
    pub download_file: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Format of this installation, hence of the release file to offer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Msi,
    PortableExe,
    Deb,
    Rpm,
    Pacman,
    AppImage,
    LinuxBinary,
}

impl Format {
    /// The `bundled-plugins` folder is created by every installer (MSI, the
    /// Linux packages) and absent from portable formats — the same signal as
    /// the seeding of shipped plugins (`plugins::bundled_plugins_dir`). On
    /// Linux, which package it was is written next to it by the package
    /// itself (`package-format`: `deb`, `rpm`, `pacman`); a `.deb` from
    /// before that file carries none.
    fn detect(app: &AppHandle) -> Option<Format> {
        let dir = plugins::bundled_plugins_dir(app);
        let installed = dir.as_ref().is_some_and(|d| d.is_dir());
        if cfg!(windows) {
            Some(if installed {
                Format::Msi
            } else {
                Format::PortableExe
            })
        } else if cfg!(target_os = "linux") {
            Some(if installed {
                let marker = dir
                    .and_then(|d| Some(d.parent()?.join("package-format")))
                    .and_then(|p| std::fs::read_to_string(p).ok());
                Format::linux_package(marker.as_deref())
            } else if std::env::var_os("APPIMAGE").is_some() {
                Format::AppImage
            } else {
                Format::LinuxBinary
            })
        } else {
            None
        }
    }

    /// Installed Linux package, from the content of its `package-format`.
    fn linux_package(marker: Option<&str>) -> Format {
        match marker.map(str::trim) {
            Some("rpm") => Format::Rpm,
            Some("pacman") => Format::Pacman,
            _ => Format::Deb,
        }
    }

    /// Names published by the xtask (`publish_dist`): `kroki_deskapp-<version>.msi`,
    /// `…-<version>-linux-<arch>-<distro>.deb`… The distro tag is not
    /// hard-coded here: it is the build's, and may change.
    fn matches(self, name: &str) -> bool {
        if !name.starts_with(concat!(env!("CARGO_PKG_NAME"), "-")) {
            return false;
        }
        let linux = name.contains(&format!("-linux-{}-", std::env::consts::ARCH));
        match self {
            Format::Msi => name.ends_with(".msi"),
            Format::PortableExe => name.ends_with(".exe"),
            Format::Deb => linux && name.ends_with(".deb"),
            Format::Rpm => linux && name.ends_with(".rpm"),
            Format::Pacman => linux && name.ends_with(".pkg.tar.zst"),
            Format::AppImage => linux && name.ends_with(".AppImage"),
            Format::LinuxBinary => {
                linux
                    && ![".deb", ".rpm", ".pkg.tar.zst", ".AppImage"]
                        .iter()
                        .any(|ext| name.ends_with(ext))
            }
        }
    }
}

/// Starts the automatic check (`setup`): once now, then at every wake-up;
/// `auto_check` decides whether a request takes place.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        if let Some(info) = tauri::async_runtime::block_on(auto_check(&app)) {
            *PENDING.lock().unwrap() = Some(info);
            let _ = app.emit("update-available", ());
        }
        std::thread::sleep(AUTO_WAKE);
    });
}

/// `None` if the check does not take place (setting disabled, already done
/// less than a day ago), if it fails, or if the application is up to date.
async fn auto_check(app: &AppHandle) -> Option<UpdateInfo> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    {
        let settings = app.state::<SettingsState>();
        let mut s = settings.0.lock().unwrap();
        let recent = s.update_checked_at <= now && now - s.update_checked_at < AUTO_INTERVAL_SECS;
        if !s.update_check || recent {
            return None;
        }
        // Stamped before the request: a network that blocks GitHub must not
        // be hit at every wake-up.
        s.update_checked_at = now;
    }
    commands::save_settings(app);
    fetch(app).await.ok().filter(|info| info.newer)
}

/// Takes the update found by the automatic check, if any: the window that
/// gets it shows the notice, the others get `None`.
#[tauri::command]
pub fn take_pending_update() -> Option<UpdateInfo> {
    PENDING.lock().unwrap().take()
}

/// On-demand check (Info dialog, « Informations »): always a request, and the
/// error bubbles up to be displayed.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<UpdateInfo, String> {
    fetch(&app)
        .await
        .map_err(|e| tr!("error.update.failed", error = e))
}

/// `fetch_release` traced in the log (the app's only network request).
async fn fetch(app: &AppHandle) -> Result<UpdateInfo, String> {
    let result = fetch_release(app).await;
    match &result {
        Ok(info) => crate::journal::info(
            "updates",
            format!(
                "latest release {}, running {}{}",
                info.latest,
                info.current,
                if info.newer {
                    " (update available)"
                } else {
                    ""
                }
            ),
        ),
        Err(e) => crate::journal::warn("updates", format!("update check failed: {e}")),
    }
    result
}

async fn fetch_release(app: &AppHandle) -> Result<UpdateInfo, String> {
    let api = format!(
        "{}/releases/latest",
        REPOSITORY.replacen("https://github.com/", "https://api.github.com/repos/", 1)
    );
    // Shared client: it already carries the User-Agent, required by the GitHub API.
    let client = app.state::<KrokiState>().client.clone();
    let resp = client
        .get(&api)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let body = resp.bytes().await.map_err(|e| e.to_string())?;
    let release: Release = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    Ok(update_info(&release, Format::detect(app)))
}

fn update_info(release: &Release, format: Option<Format>) -> UpdateInfo {
    let current = env!("CARGO_PKG_VERSION");
    let latest = release.tag_name.trim().trim_start_matches('v').to_string();
    let release_url = format!("{REPOSITORY}/releases/latest");
    // The only URL read from the response: opened in the browser, it must
    // remain a release file of this repository.
    let downloads = format!("{REPOSITORY}/releases/download/");
    let asset = format.and_then(|f| {
        release
            .assets
            .iter()
            .find(|a| f.matches(&a.name) && a.browser_download_url.starts_with(&downloads))
    });
    UpdateInfo {
        current,
        newer: version_less(current, &latest),
        latest,
        download_url: asset.map_or_else(|| release_url.clone(), |a| a.browser_download_url.clone()),
        download_file: asset.map(|a| a.name.clone()),
        release_url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The files of a real release (3.27.0), architecture aside.
    fn release(tag: &str) -> Release {
        let arch = std::env::consts::ARCH;
        let names = [
            "barchart-1.0.1.kdext".to_string(),
            "latex-doc-1.5.0.kdext".to_string(),
            format!("kroki_deskapp-3.27.0-linux-{arch}-debian12"),
            format!("kroki_deskapp-3.27.0-linux-{arch}-debian12.AppImage"),
            format!("kroki_deskapp-3.27.0-linux-{arch}-debian12.deb"),
            format!("kroki_deskapp-3.27.0-linux-{arch}-debian12.rpm"),
            format!("kroki_deskapp-3.27.0-linux-{arch}-debian12.pkg.tar.zst"),
            "kroki_deskapp-3.27.0.exe".to_string(),
            "kroki_deskapp-3.27.0.msi".to_string(),
        ];
        Release {
            tag_name: tag.to_string(),
            assets: names
                .into_iter()
                .map(|name| Asset {
                    browser_download_url: format!("{REPOSITORY}/releases/download/{tag}/{name}"),
                    name,
                })
                .collect(),
        }
    }

    fn file(format: Format) -> Option<String> {
        update_info(&release("v3.27.0"), Some(format)).download_file
    }

    #[test]
    fn depot_github() {
        assert!(
            REPOSITORY.starts_with("https://github.com/"),
            "{REPOSITORY}"
        );
    }

    #[test]
    fn comparaison_au_tag() {
        let info = |tag: &str| update_info(&release(tag), None);
        assert!(info("v999.0.0").newer);
        assert!(!info(&format!("v{}", env!("CARGO_PKG_VERSION"))).newer);
        assert!(!info("v0.1.0").newer);
        assert_eq!(info("v3.4.5").latest, "3.4.5");
    }

    #[test]
    fn fichier_selon_le_format() {
        let linux = format!(
            "kroki_deskapp-3.27.0-linux-{}-debian12",
            std::env::consts::ARCH
        );
        assert_eq!(
            file(Format::Msi).as_deref(),
            Some("kroki_deskapp-3.27.0.msi")
        );
        assert_eq!(
            file(Format::PortableExe).as_deref(),
            Some("kroki_deskapp-3.27.0.exe")
        );
        assert_eq!(file(Format::LinuxBinary), Some(linux.clone()));
        assert_eq!(file(Format::Deb), Some(format!("{linux}.deb")));
        assert_eq!(file(Format::Rpm), Some(format!("{linux}.rpm")));
        assert_eq!(file(Format::Pacman), Some(format!("{linux}.pkg.tar.zst")));
        assert_eq!(file(Format::AppImage), Some(format!("{linux}.AppImage")));
    }

    #[test]
    fn paquet_linux_selon_le_marqueur() {
        assert_eq!(Format::linux_package(Some("rpm\n")), Format::Rpm);
        assert_eq!(Format::linux_package(Some("pacman\n")), Format::Pacman);
        assert_eq!(Format::linux_package(Some("deb\n")), Format::Deb);
        // .deb from before the marker.
        assert_eq!(Format::linux_package(None), Format::Deb);
    }

    #[test]
    fn repli_sur_la_page_de_release() {
        // Unknown format.
        let info = update_info(&release("v3.27.0"), None);
        assert_eq!(
            (info.download_file, info.download_url),
            (None, info.release_url)
        );
        // File absent from the release.
        let mut r = release("v3.27.0");
        r.assets.retain(|a| !a.name.ends_with(".msi"));
        assert_eq!(update_info(&r, Some(Format::Msi)).download_file, None);
        // URL outside the repository's releases.
        let mut r = release("v3.27.0");
        for a in &mut r.assets {
            a.browser_download_url = format!("https://example.com/{}", a.name);
        }
        let info = update_info(&r, Some(Format::Msi));
        assert_eq!(
            (info.download_file, info.download_url),
            (None, info.release_url)
        );
    }
}
