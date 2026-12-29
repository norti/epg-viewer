import { invoke, listen, hasTauri } from "./state.js";
import { t, getCurrentLang, addLanguageChangeListener } from "./i18n.js";
import { isAndroid, setSyncWakeLock } from "./platform.js";
import { formatByteSize, setExportImportStatus } from "./ui.js";
import { Icons } from "../utils/icons.js";

let aboutRepoUrl = "https://github.com/norti/epg-viewer";
let currentAppVersion = "";
let lastCheckResult = null;
let lastCheckResultLang = null;
let isCheckingUpdates = false;
let isInstallingUpdate = false;
let expandedPreviousVersions = new Set();
let currentChangelogCollapsed = false;

function normalizeVersionKey(raw) {
  return String(raw || "")
    .trim()
    .replace(/^v/i, "");
}

function parseSemverTuple(raw) {
  const norm = normalizeVersionKey(raw);
  const match = /^(\d+)\.(\d+)\.(\d+)/.exec(norm);
  if (!match) return null;
  return [Number(match[1]), Number(match[2]), Number(match[3])];
}

function compareSemverDesc(a, b) {
  const ta = parseSemverTuple(a);
  const tb = parseSemverTuple(b);
  if (ta && tb) {
    for (let i = 0; i < 3; i++) {
      if (tb[i] !== ta[i]) return tb[i] - ta[i];
    }
    return 0;
  }
  if (ta) return -1;
  if (tb) return 1;
  return 0;
}

export function partitionAboutReleases(allReleases, currentVersion, fallbackLatest = null) {
  const list = Array.isArray(allReleases) ? allReleases.filter((r) => r && r.version) : [];
  if (list.length === 0) {
    return {
      currentRelease: fallbackLatest || null,
      previousReleases: [],
    };
  }

  const seen = new Set();
  const unique = [];
  for (const rel of list) {
    const key = normalizeVersionKey(rel.version).toLowerCase();
    if (!key || seen.has(key)) continue;
    seen.add(key);
    unique.push(rel);
  }
  unique.sort((a, b) => compareSemverDesc(a.version, b.version));

  const curTuple = parseSemverTuple(currentVersion);
  const curKey = normalizeVersionKey(currentVersion).toLowerCase();

  let eligible = unique;
  if (curTuple) {
    const atOrBelowCurrent = unique.filter((rel) => {
      const tuple = parseSemverTuple(rel.version);
      if (!tuple) return true;
      return compareSemverDesc(rel.version, currentVersion) >= 0;
    });
    if (atOrBelowCurrent.length > 0) {
      eligible = atOrBelowCurrent;
    }
  }

  let currentIdx = curKey
    ? eligible.findIndex((rel) => normalizeVersionKey(rel.version).toLowerCase() === curKey)
    : -1;
  if (currentIdx < 0) currentIdx = 0;

  const currentRelease = eligible[currentIdx] || fallbackLatest || null;
  const previousReleases = eligible.filter((_, idx) => idx !== currentIdx);

  return { currentRelease, previousReleases };
}

function formatReleaseDate(isoStr) {
  if (!isoStr || typeof isoStr !== "string") return "";
  const d = new Date(isoStr);
  if (Number.isNaN(d.getTime())) return isoStr.slice(0, 10);
  const locale = getCurrentLang() === "english" ? "en-US" : "hu-HU";
  return d.toLocaleDateString(locale, {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
  });
}

function appendReleaseListItems(listEl, items) {
  const safeItems = Array.isArray(items) ? items : [];
  if (safeItems.length === 0) {
    const li = document.createElement("li");
    li.className = "about-changelog-empty";
    li.textContent = t("about_no_changelog");
    listEl.appendChild(li);
    return;
  }

  for (const item of safeItems) {
    const li = document.createElement("li");
    li.textContent = item;
    listEl.appendChild(li);
  }
}

function syncPreviousToggleAllButton(toggleAllBtn, prevReleases) {
  if (!toggleAllBtn) return;
  const allExpanded =
    prevReleases.length > 0 &&
    prevReleases.every((rel) =>
      expandedPreviousVersions.has(normalizeVersionKey(rel.version).toLowerCase()),
    );
  const iconEl = toggleAllBtn.querySelector(".about-prev-toggle-all-icon");
  const labelEl = toggleAllBtn.querySelector(".about-prev-toggle-all-label");
  if (iconEl) {
    iconEl.innerHTML = Icons.get(allExpanded ? "fold-up" : "fold-down", { size: 13 });
  }
  if (labelEl) {
    labelEl.textContent = allExpanded ? t("airing_collapse_all") : t("airing_expand_all");
  }
}

export function renderAboutChangelog(allReleases, currentVersion = currentAppVersion, fallbackLatest = null) {
  const metaEl = document.getElementById("aboutChangelogMeta");
  const listEl = document.getElementById("aboutChangelogList");
  const prevContainer = document.getElementById("aboutPreviousChangelogs");
  const currentWrapEl = document.getElementById("aboutCurrentRelease");
  const currentToggleBtn = document.getElementById("aboutCurrentChangelogToggle");
  const currentChevronEl = document.getElementById("aboutCurrentChangelogChevron");
  if (!metaEl || !listEl) return;

  const syncCurrentCollapseUi = () => {
    if (currentWrapEl) {
      currentWrapEl.classList.toggle("is-collapsed", currentChangelogCollapsed);
    }
    if (currentToggleBtn) {
      currentToggleBtn.setAttribute("aria-expanded", String(!currentChangelogCollapsed));
    }
    if (currentChevronEl) {
      currentChevronEl.innerHTML = Icons.get(
        currentChangelogCollapsed ? "chevron-right" : "chevron-down",
        { size: 14 },
      );
    }
  };
  if (currentToggleBtn) {
    currentToggleBtn.onclick = () => {
      currentChangelogCollapsed = !currentChangelogCollapsed;
      syncCurrentCollapseUi();
    };
  }
  syncCurrentCollapseUi();

  listEl.innerHTML = "";
  if (prevContainer) {
    prevContainer.innerHTML = "";
    prevContainer.classList.add("u-hidden");
  }

  const { currentRelease, previousReleases } = partitionAboutReleases(
    allReleases,
    currentVersion,
    fallbackLatest,
  );

  if (!currentRelease) {
    metaEl.textContent = "";
    const li = document.createElement("li");
    li.className = "about-changelog-empty";
    li.textContent = t("about_no_changelog");
    listEl.appendChild(li);
    return;
  }

  const dateText = formatReleaseDate(currentRelease.pubDate);
  metaEl.textContent = dateText
    ? `v${currentRelease.version} (${dateText})`
    : `v${currentRelease.version}`;

  appendReleaseListItems(listEl, currentRelease.items);

  if (!prevContainer || previousReleases.length === 0) return;

  prevContainer.classList.remove("u-hidden");

  const sectionHeader = document.createElement("div");
  sectionHeader.className = "about-prev-header";

  const titleGroup = document.createElement("div");
  titleGroup.className = "about-prev-title-group";

  const titleEl = document.createElement("span");
  titleEl.className = "about-prev-title";
  titleEl.textContent = t("about_previous_versions");
  titleGroup.appendChild(titleEl);

  const countBadge = document.createElement("span");
  countBadge.className = "about-prev-count";
  countBadge.textContent = String(previousReleases.length);
  titleGroup.appendChild(countBadge);
  sectionHeader.appendChild(titleGroup);

  const toggleAllBtn = document.createElement("button");
  toggleAllBtn.type = "button";
  toggleAllBtn.className = "airing-collapse-all-btn about-prev-toggle-all-btn";

  const toggleAllIcon = document.createElement("span");
  toggleAllIcon.className = "about-prev-toggle-all-icon";
  toggleAllBtn.appendChild(toggleAllIcon);

  const toggleAllLabel = document.createElement("span");
  toggleAllLabel.className = "about-prev-toggle-all-label";
  toggleAllBtn.appendChild(toggleAllLabel);

  sectionHeader.appendChild(toggleAllBtn);
  prevContainer.appendChild(sectionHeader);

  const listWrap = document.createElement("div");
  listWrap.className = "about-prev-list";

  const releaseEntries = [];

  previousReleases.forEach((rel, idx) => {
    const verKey = normalizeVersionKey(rel.version).toLowerCase();
    const isExpanded = expandedPreviousVersions.has(verKey);
    const bodyId = `aboutPrevReleaseBody_${idx}`;

    const itemEl = document.createElement("div");
    itemEl.className = isExpanded
      ? "about-prev-release"
      : "about-prev-release is-collapsed";
    itemEl.dataset.version = verKey;

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "about-prev-release-toggle";
    btn.setAttribute("aria-expanded", String(isExpanded));
    btn.setAttribute("aria-controls", bodyId);

    const chevron = document.createElement("span");
    chevron.className = "about-prev-chevron";
    chevron.innerHTML = Icons.get(isExpanded ? "chevron-down" : "chevron-right", { size: 14 });
    btn.appendChild(chevron);

    const verLabel = document.createElement("span");
    verLabel.className = "about-prev-version";
    verLabel.textContent = `v${rel.version}`;
    btn.appendChild(verLabel);

    const relDate = formatReleaseDate(rel.pubDate);
    if (relDate) {
      const dateLabel = document.createElement("span");
      dateLabel.className = "about-prev-date";
      dateLabel.textContent = relDate;
      btn.appendChild(dateLabel);
    }

    const bodyEl = document.createElement("div");
    bodyEl.className = "about-prev-release-body";
    bodyEl.id = bodyId;

    const ul = document.createElement("ul");
    ul.className = "about-changelog-list about-prev-release-list";
    appendReleaseListItems(ul, rel.items);
    bodyEl.appendChild(ul);

    const setExpanded = (nextExpanded) => {
      itemEl.classList.toggle("is-collapsed", !nextExpanded);
      btn.setAttribute("aria-expanded", String(nextExpanded));
      chevron.innerHTML = Icons.get(nextExpanded ? "chevron-down" : "chevron-right", { size: 14 });
      if (nextExpanded) {
        expandedPreviousVersions.add(verKey);
      } else {
        expandedPreviousVersions.delete(verKey);
      }
    };

    btn.onclick = () => {
      const nextExpanded = itemEl.classList.contains("is-collapsed");
      setExpanded(nextExpanded);
      syncPreviousToggleAllButton(toggleAllBtn, previousReleases);
    };

    itemEl.appendChild(btn);
    itemEl.appendChild(bodyEl);
    listWrap.appendChild(itemEl);
    releaseEntries.push({ setExpanded });
  });

  toggleAllBtn.onclick = () => {
    const allExpanded = previousReleases.every((rel) =>
      expandedPreviousVersions.has(normalizeVersionKey(rel.version).toLowerCase()),
    );
    const nextExpanded = !allExpanded;
    for (const entry of releaseEntries) {
      entry.setExpanded(nextExpanded);
    }
    syncPreviousToggleAllButton(toggleAllBtn, previousReleases);
  };

  syncPreviousToggleAllButton(toggleAllBtn, previousReleases);
  prevContainer.appendChild(listWrap);
}

export async function loadAboutTab({ preserveExpanded = false } = {}) {
  if (!hasTauri()) return;
  if (!preserveExpanded) {
    expandedPreviousVersions = new Set();
    currentChangelogCollapsed = false;
  }

  try {
    const info = await invoke("get_app_about_info", {
      lang: getCurrentLang(),
    });

    const authorEl = document.getElementById("aboutAuthorValue");
    const versionEl = document.getElementById("aboutVersionValue");
    const repoTextEl = document.getElementById("aboutRepoUrlText");

    currentAppVersion = info.version || "";
    if (authorEl) authorEl.textContent = info.author || "norti";
    if (versionEl) versionEl.textContent = `v${info.version}`;
    if (info.repoUrl) {
      aboutRepoUrl = info.repoUrl;
      if (repoTextEl) repoTextEl.textContent = info.repoUrl;
    }

    const currentLang = getCurrentLang();
    const remoteReleases =
      lastCheckResultLang === currentLang &&
      Array.isArray(lastCheckResult?.allReleases) &&
      lastCheckResult.allReleases.length > 0
        ? lastCheckResult.allReleases
        : null;
    const releasesToShow =
      remoteReleases ||
      (Array.isArray(info.allReleases) && info.allReleases.length > 0 ? info.allReleases : []);
    const fallbackRelease =
      (lastCheckResultLang === currentLang ? lastCheckResult?.latestRelease : null) ||
      info.latestRelease ||
      null;
    renderAboutChangelog(releasesToShow, currentAppVersion, fallbackRelease);
  } catch (err) {
    console.error("Failed to load About info:", err);
  }
}

export function closeUpdateModal() {
  if (isInstallingUpdate) return;
  const overlay = document.getElementById("updateAvailableOverlay");
  if (overlay) overlay.classList.remove("active");
}

function openUpdateModal(result) {
  const overlay = document.getElementById("updateAvailableOverlay");
  const pillEl = document.getElementById("updateVersionPill");
  const metaEl = document.getElementById("updateMetaLine");
  const containerEl = document.getElementById("updateChangelogContainer");
  const progressBox = document.getElementById("updateProgressBox");
  const progressFill = document.getElementById("updateProgressFill");
  const progressText = document.getElementById("updateProgressText");
  const errorBox = document.getElementById("updateErrorBox");
  const installBtn = document.getElementById("updateInstallBtn");
  const laterBtn = document.getElementById("updateLaterBtn");
  const closeBtn = document.getElementById("updateModalClose");

  if (!overlay || !containerEl) return;

  if (pillEl) {
    pillEl.textContent = `v${result.currentVersion} → v${result.latestVersion}`;
  }

  if (metaEl) {
    const parts = [];
    const dateStr = formatReleaseDate(result.pubDate);
    if (dateStr) parts.push(`${t("update_release_date")} ${dateStr}`);
    if (result.sizeBytes && result.sizeBytes > 0) {
      parts.push(`${t("update_installer_size")} ${formatByteSize(result.sizeBytes)}`);
    }
    metaEl.textContent = parts.join("  •  ");
    metaEl.classList.toggle("u-hidden", parts.length === 0);
  }

  containerEl.innerHTML = "";
  const releases = Array.isArray(result.releases) ? result.releases : [];
  if (releases.length === 0) {
    const empty = document.createElement("div");
    empty.className = "empty-list-message";
    empty.textContent = t("about_no_changelog");
    containerEl.appendChild(empty);
  } else {
    for (const rel of releases) {
      const block = document.createElement("div");
      block.className = "update-release-block";

      const header = document.createElement("div");
      header.className = "update-release-header";

      const verSpan = document.createElement("span");
      verSpan.textContent = `v${rel.version}`;
      header.appendChild(verSpan);

      const relDate = formatReleaseDate(rel.pubDate);
      if (relDate) {
        const dateSpan = document.createElement("span");
        dateSpan.className = "update-release-date";
        dateSpan.textContent = relDate;
        header.appendChild(dateSpan);
      }
      block.appendChild(header);

      const ul = document.createElement("ul");
      ul.className = "update-release-list";
      const items = Array.isArray(rel.items) ? rel.items : [];
      if (items.length === 0) {
        const li = document.createElement("li");
        li.textContent = t("about_no_changelog");
        ul.appendChild(li);
      } else {
        for (const item of items) {
          const li = document.createElement("li");
          li.textContent = item;
          ul.appendChild(li);
        }
      }
      block.appendChild(ul);
      containerEl.appendChild(block);
    }
  }

  if (progressBox) progressBox.classList.add("u-hidden");
  if (progressFill) progressFill.style.width = "0%";
  if (progressText) progressText.textContent = "";
  if (errorBox) {
    errorBox.classList.add("u-hidden");
    errorBox.textContent = "";
  }
  if (installBtn) installBtn.disabled = false;
  if (laterBtn) laterBtn.disabled = false;
  if (closeBtn) closeBtn.disabled = false;

  overlay.classList.add("active");
}

async function startUpdateInstall() {
  if (isInstallingUpdate || !hasTauri()) return;

  const progressBox = document.getElementById("updateProgressBox");
  const progressFill = document.getElementById("updateProgressFill");
  const progressText = document.getElementById("updateProgressText");
  const errorBox = document.getElementById("updateErrorBox");
  const installBtn = document.getElementById("updateInstallBtn");
  const laterBtn = document.getElementById("updateLaterBtn");
  const closeBtn = document.getElementById("updateModalClose");

  isInstallingUpdate = true;
  if (installBtn) installBtn.disabled = true;
  if (laterBtn) laterBtn.disabled = true;
  if (closeBtn) closeBtn.disabled = true;
  if (errorBox) {
    errorBox.classList.add("u-hidden");
    errorBox.textContent = "";
  }
  if (progressBox) progressBox.classList.remove("u-hidden");
  if (progressFill) progressFill.style.width = "0%";
  if (progressText) progressText.textContent = t("update_downloading");

  let unlistenProgress = () => {};
  let unlistenFinished = () => {};

  try {
    if (isAndroid()) {
      await setSyncWakeLock(true);
    }

    unlistenProgress = await listen("update-download-progress", (event) => {
      const payload = event?.payload || {};
      const downloaded = Number(payload.downloaded || 0);
      const total = payload.total ? Number(payload.total) : 0;
      if (total > 0) {
        const pct = Math.min(100, Math.round((downloaded / total) * 100));
        if (progressFill) progressFill.style.width = `${pct}%`;
        if (progressText) {
          progressText.textContent = `${t("update_downloading")} ${pct}% (${formatByteSize(downloaded)} / ${formatByteSize(total)})`;
        }
      } else if (progressText) {
        progressText.textContent = `${t("update_downloading")} (${formatByteSize(downloaded)})`;
      }
    });

    unlistenFinished = await listen("update-download-finished", () => {
      if (progressFill) progressFill.style.width = "100%";
      if (progressText) progressText.textContent = t("update_installing");
    });

    await invoke("install_available_update");

    if (isAndroid()) {
      if (progressFill) progressFill.style.width = "100%";
      if (progressText) progressText.textContent = t("update_android_installer_opened");
      if (installBtn) installBtn.disabled = false;
      if (laterBtn) laterBtn.disabled = false;
      if (closeBtn) closeBtn.disabled = false;
      isInstallingUpdate = false;
    }
  } catch (err) {
    const rawMsg = String(err || "");
    if (errorBox) {
      errorBox.textContent = rawMsg.includes("ANDROID_INSTALL_PERMISSION_REQUIRED")
        ? t("update_android_permission_required")
        : rawMsg;
      errorBox.classList.remove("u-hidden");
    }
    if (progressBox) progressBox.classList.add("u-hidden");
    if (installBtn) installBtn.disabled = false;
    if (laterBtn) laterBtn.disabled = false;
    if (closeBtn) closeBtn.disabled = false;
    isInstallingUpdate = false;
  } finally {
    if (isAndroid()) {
      setSyncWakeLock(false);
    }
    try {
      unlistenProgress();
    } catch (_) {
      // ignore cleanup error
    }
    try {
      unlistenFinished();
    } catch (_) {
      // ignore cleanup error
    }
  }
}

export async function checkForUpdates({ force = true, silent = false } = {}) {
  if (!hasTauri() || isCheckingUpdates) return null;

  const checkBtn = document.getElementById("checkUpdatesBtn");
  isCheckingUpdates = true;
  if (!silent && checkBtn) checkBtn.disabled = true;
  if (!silent) {
    setExportImportStatus("aboutUpdateStatus", t("about_checking"), "loading");
  }

  try {
    const result = await invoke("check_for_updates", {
      force,
      lang: getCurrentLang(),
    });

    if (!result || !result.checked) {
      return result;
    }

    lastCheckResult = result;
    lastCheckResultLang = getCurrentLang();
    if (result.currentVersion) {
      currentAppVersion = result.currentVersion;
    }

    const resultReleases = Array.isArray(result.allReleases) ? result.allReleases : [];

    if (result.updateAvailable) {
      if (!silent) {
        setExportImportStatus(
          "aboutUpdateStatus",
          t("about_update_available", { version: result.latestVersion }),
          "success",
        );
      }
      if (resultReleases.length > 0 || result.latestRelease) {
        renderAboutChangelog(resultReleases, currentAppVersion, result.latestRelease);
      }
      openUpdateModal(result);
    } else {
      if (!silent) {
        setExportImportStatus(
          "aboutUpdateStatus",
          t("about_up_to_date"),
          "success",
        );
      }
      if (resultReleases.length > 0 || result.latestRelease) {
        renderAboutChangelog(resultReleases, currentAppVersion, result.latestRelease);
      }
    }

    return result;
  } catch (err) {
    if (!silent) {
      setExportImportStatus(
        "aboutUpdateStatus",
        `${t("about_check_error")} ${err}`,
        "error",
      );
    } else {
      console.warn("[updater] Silent startup update check failed:", err);
    }
    return null;
  } finally {
    isCheckingUpdates = false;
    if (!silent && checkBtn) checkBtn.disabled = false;
  }
}

export function initUpdater() {
  const checkBtn = document.getElementById("checkUpdatesBtn");
  if (checkBtn) {
    checkBtn.onclick = () => checkForUpdates({ force: true, silent: false });
  }

  const repoBtn = document.getElementById("aboutRepoLinkBtn");
  if (repoBtn) {
    repoBtn.onclick = () => {
      if (hasTauri() && aboutRepoUrl) {
        invoke("open_url", { url: aboutRepoUrl }).catch((err) =>
          console.error("Failed to open repo URL:", err),
        );
      }
    };
  }

  const closeBtn = document.getElementById("updateModalClose");
  if (closeBtn) closeBtn.onclick = closeUpdateModal;

  const laterBtn = document.getElementById("updateLaterBtn");
  if (laterBtn) laterBtn.onclick = closeUpdateModal;

  const installBtn = document.getElementById("updateInstallBtn");
  if (installBtn) installBtn.onclick = startUpdateInstall;

  addLanguageChangeListener(() => {
    const aboutPane = document.getElementById("tabPaneAbout");
    if (aboutPane && aboutPane.classList.contains("active")) {
      loadAboutTab({ preserveExpanded: true });
    }
  });
}

export function scheduleStartupUpdateCheck() {
  if (!hasTauri()) return;
  setTimeout(() => {
    checkForUpdates({ force: false, silent: true });
  }, 4000);
}
