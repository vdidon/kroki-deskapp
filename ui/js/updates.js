// @ts-check
// Updates (updates.rs): notification only, nothing is installed. The automatic
// check runs in the backend for the whole life of the process (setting, once a
// day); what it finds waits there until a focused window takes it, so the
// notice is shown where the user is looking — a check landing while the
// application sits in the background is shown at the next focus. On demand
// from the Info (« Informations ») dialog (info.js). Two links, opened in the
// browser: the file suited to this installation, and the release page
// (release notes).

import { invoke, listen } from "./app.js";
import { t } from "./i18n.js";
import { showToast } from "./session.js";

/** @typedef {import("../../types/ipc").UpdateInfo} UpdateInfo */

/** @param {string} href */
function openUrl(href) {
  invoke("open_link", { baseDir: "", href });
}

/**
 * Release file suited to this installation (or, failing that, its page).
 * @param {UpdateInfo} info
 */
export function openDownload(info) {
  openUrl(info.download_url);
}

/** @param {UpdateInfo} info */
export function openRelease(info) {
  openUrl(info.release_url);
}

/**
 * Result of an on-demand `check_update`; the error is already a translated message.
 * @returns {Promise<UpdateInfo>}
 */
export function checkForUpdate() {
  return invoke("check_update");
}

/** Shows the update found by the automatic check, if no window took it yet. */
async function showPendingUpdate() {
  let info;
  try {
    info = await invoke("take_pending_update");
  } catch {
    return;
  }
  if (!info) return;
  showToast(t("update.available", { version: info.latest }), false, [
    { label: t("update.download"), title: info.download_file, run: () => openDownload(/** @type {UpdateInfo} */ (info)) },
    { label: t("update.release_notes"), secondary: true, run: () => openRelease(/** @type {UpdateInfo} */ (info)) },
  ]);
}

export async function initUpdates() {
  // `update-available` is a mere signal: only a focused window takes the
  // notice, the others leave it for the next focus.
  await listen("update-available", () => {
    if (document.hasFocus()) showPendingUpdate();
  });
  window.addEventListener("focus", () => showPendingUpdate());
  // Found before this window listened (the check starts with the process).
  if (document.hasFocus()) showPendingUpdate();
}
