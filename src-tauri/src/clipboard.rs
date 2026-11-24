//! `Ctrl+V` outside a text field (`paste` listener in `ui/js/main.js`):
//! opens the file(s) the clipboard names, otherwise shows its text as a new
//! document.
//!
//! - **Files copied in Explorer** (`CF_HDROP`, Windows): read here, the webview
//!   only sees nameless `File`s. Folders are expanded as for a drop.
//! - **Text whose every line names an openable file** (document, `.kdws`,
//!   `.kdext`): absolute path, Explorer's « Copy as path » quotes, `file://`
//!   URI, optional `#fragment` (`modele.tex#eq:x`, same syntax as the command
//!   line). A relative path is text: relative to what?
//! - **Anything else**: the text is written to a `.md` file in the cache folder
//!   and opened like any document — the whole pipeline (source view, search,
//!   export, session) works on it unchanged, an in-memory document would have
//!   needed a second path through all of it.
//!
//! Such a file lives as long as its tab: `release` deletes it when the last
//! tab showing it closes (window closed included), and `init` empties the
//! folder at startup — no tab is restored then, so nothing there is shown, and
//! a crash leaves nothing behind for long. A `.kdws` saved with such a tab
//! reports it missing on reopening, like any deleted file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use tauri::{AppHandle, Manager};

use crate::manager::{self, FileArg};
use crate::state::{path_key, AppState};

/// Above this many lines, the text is a document, not a list of paths.
const MAX_PATH_LINES: usize = 64;

/// Canonical folder of the clipboard documents, set by `init`.
static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Startup (`setup`): creates the folder and empties it.
pub fn init(app: &AppHandle) {
    let dir = match app.path().app_cache_dir() {
        Ok(d) => d.join("clipboard"),
        Err(e) => {
            crate::journal::warn("clipboard", format!("no cache folder: {e}"));
            return;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        crate::journal::warn("clipboard", format!("cannot create {}: {e}", dir.display()));
        return;
    }
    let Ok(dir) = dunce::canonicalize(&dir) else {
        return;
    };
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let _ = DIR.set(dir);
}

/// A tab showing `path` was closed: deletes the file if it is a clipboard
/// document no other tab still shows.
pub fn release(app: &AppHandle, path: &Path) {
    let Some(dir) = DIR.get() else {
        return;
    };
    if path.parent().map(path_key) != Some(path_key(dir)) {
        return;
    }
    let key = path_key(path);
    let shown = {
        let st = app.state::<AppState>();
        let st = st.0.lock().unwrap();
        st.docs.values().any(|d| path_key(&d.path) == key)
    };
    if !shown {
        let _ = std::fs::remove_file(path);
    }
}

pub fn paste(app: &AppHandle, label: &str, text: &str) {
    #[cfg(windows)]
    if let Some(files) = clipboard_files() {
        let docs = manager::expand_dropped_docs(&files);
        if !docs.is_empty() {
            manager::open_mixed_paths(app, label, &docs);
            return;
        }
    }
    if let Some(args) = path_args(text) {
        manager::open_file_args(app, label, &args);
        return;
    }
    if text.trim().is_empty() {
        return;
    }
    match write_document(text) {
        Ok(path) => manager::open_paths_in_window(app, label, &[path]),
        Err(e) => crate::journal::error("clipboard", format!("cannot store the pasted text: {e}")),
    }
}

/// The text as a list of openable files, or `None` as soon as one line is
/// not one.
fn path_args(text: &str) -> Option<Vec<FileArg>> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() || lines.len() > MAX_PATH_LINES {
        return None;
    }
    lines
        .into_iter()
        .map(|line| {
            let raw = unquote(line);
            let raw = match raw.strip_prefix("file://") {
                Some(rest) => file_uri_to_path(rest).to_string_lossy().into_owned(),
                None => raw.to_string(),
            };
            if !Path::new(&raw).is_absolute() {
                return None;
            }
            let arg = manager::resolve_file_arg(&raw, Path::new(""))?;
            let p = &arg.path;
            let openable = manager::is_supported_doc(p)
                || crate::session::is_session_file(p)
                || crate::plugins::is_plugin_archive(p);
            openable.then_some(arg)
        })
        .collect()
}

/// Strips the quotes of Explorer's « Copy as path » (`"C:\a b\x.md"`).
fn unquote(s: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = s.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner;
        }
    }
    s
}

/// Converts the remainder of a `file://` URI into a path. `dunce::canonicalize`
/// validates afterwards; an approximate conversion is filtered out by `is_file`.
pub fn file_uri_to_path(rest: &str) -> PathBuf {
    let decoded = crate::plugins::percent_decode(rest);
    #[cfg(windows)]
    {
        match decoded.strip_prefix('/') {
            // "/C:/dir/x.md" → local drive
            Some(drive) => PathBuf::from(drive.replace('/', "\\")),
            // "server/share/x" → UNC
            None => PathBuf::from(format!("\\\\{}", decoded.replace('/', "\\"))),
        }
    }
    #[cfg(not(windows))]
    {
        // "/home/x" or "localhost/home/x"
        PathBuf::from(decoded.strip_prefix("localhost").unwrap_or(&decoded))
    }
}

/// Files copied in Explorer (`CF_HDROP`). `None` if there are none or the
/// clipboard is held by another application.
#[cfg(windows)]
fn clipboard_files() -> Option<Vec<PathBuf>> {
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::HDROP;

    let format = u32::from(CF_HDROP.0);
    unsafe {
        IsClipboardFormatAvailable(format).ok()?;
        OpenClipboard(None).ok()?;
        // The clipboard owns the handle: no `DragFinish`.
        let paths = GetClipboardData(format)
            .ok()
            .map(|h| crate::drop_target::hdrop_list(HDROP(h.0)));
        let _ = CloseClipboard();
        paths
    }
}

/// Writes the text to a new `<Clipboard> <n>.md` of the clipboard folder.
fn write_document(text: &str) -> std::io::Result<PathBuf> {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let dir = DIR
        .get()
        .ok_or_else(|| std::io::Error::other("no clipboard folder (see the startup log)"))?;
    // Removed meanwhile (cache cleaner): recreated.
    std::fs::create_dir_all(dir)?;
    let base = tr!("clipboard.title");
    loop {
        let path = dir.join(format!(
            "{base} {}.md",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return dunce::canonicalize(&path);
            }
            // Not deleted at startup (held open by another program): next number.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{path_args, unquote};

    #[test]
    fn guillemets_de_copier_en_tant_que_chemin() {
        assert_eq!(unquote("\"C:\\a b\\x.md\""), "C:\\a b\\x.md");
        assert_eq!(unquote("'/tmp/x.md'"), "/tmp/x.md");
        assert_eq!(unquote("\"pas fermé"), "\"pas fermé");
    }

    #[test]
    fn chemins_ou_texte() {
        let dir = std::env::temp_dir().join(format!("kd_clipboard_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("a b.md");
        let other = dir.join("x.py");
        std::fs::write(&doc, "# a").unwrap();
        std::fs::write(&other, "").unwrap();
        let d = doc.to_string_lossy();

        let args = path_args(&format!("\"{d}\"\r\n\r\n{d}#sec\n")).unwrap();
        assert_eq!(args.len(), 2);
        assert_eq!(args[1].fragment.as_deref(), Some("sec"));
        // A non-document file, a missing file, plain text, a relative path.
        assert!(path_args(&format!("{d}\n{}", other.to_string_lossy())).is_none());
        assert!(path_args(&format!("{d}.absent")).is_none());
        assert!(path_args("# Titre\n\ndu texte").is_none());
        assert!(path_args("a b.md").is_none());
        assert!(path_args("  \n").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
