import { state, invoke, setFavoritesList } from "./state.js";
import { t, setLanguage, addLanguageChangeListener } from "./i18n.js";
import {
  isAndroid,
  safSaveTextFile,
  safReadTextFile,
  shareTextFile,
  setSyncWakeLock,
} from "./platform.js";
import {
  saveExportedText,
  readImportedText,
  summarizeSettingsBackup,
  summarizeChannelDataImport,
  escapeCsvField,
  unescapeCsvFormula,
} from "./settings-io-helper.js";
import {
  iconHtml,
  showConfirm,
  showAlert,
  showRestoreOptionsModal,
  formatByteSize,
  setExportImportStatus,
} from "./ui.js";
import { refreshSourcesFromDb } from "./sources.js";
import { refreshFavoritesModalIfOpen } from "./favorites.js";
import { fetchEPG, invalidateEpgSourceCache } from "./epg.js";
import { loadTmdbSettings, clearTmdbPosterMemoryCache } from "../tmdb/tmdb.js";
import {
  loadChannelLogosTab,
  loadChannelSortPresetsDropdown,
  loadChannelOrderSourcesDropdown,
  renderChannelOrderList,
  clearChannelLogoPreviewCache,
  invalidateChannelOrderCache,
  ensureRestoredLogosCached,
} from "./channels.js";
import { loadSettingsTab as loadTraktSettingsTab } from "../trakt/trakt-ui.js";
import { loadGoogleSettingsTab } from "../google/google-ui.js";
import { clearTraktImageCaches } from "../trakt/trakt-dashboard.js";
import { initUpdater, loadAboutTab } from "./updater.js";

let updateMobileSettingsTabIndicators = null;

function initMobileSettingsTabScrollIndicators() {
  if (!isAndroid()) return;
  const sidebar = document.querySelector("#settingsOverlay .settings-sidebar");
  if (!sidebar || !sidebar.parentNode) return;
  if (document.getElementById("settingsTabsIndicatorLeft")) return;

  const wrap = document.createElement("div");
  wrap.className = "settings-sidebar-scroll-wrap";
  sidebar.parentNode.insertBefore(wrap, sidebar);

  const leftInd = document.createElement("span");
  leftInd.id = "settingsTabsIndicatorLeft";
  leftInd.className =
    "settings-tabs-scroll-indicator settings-tabs-scroll-indicator--left u-hidden";
  leftInd.setAttribute("aria-hidden", "true");
  leftInd.innerHTML = iconHtml("chevron-left", 15);

  const rightInd = document.createElement("span");
  rightInd.id = "settingsTabsIndicatorRight";
  rightInd.className =
    "settings-tabs-scroll-indicator settings-tabs-scroll-indicator--right u-hidden";
  rightInd.setAttribute("aria-hidden", "true");
  rightInd.innerHTML = iconHtml("chevron-right", 15);

  wrap.appendChild(leftInd);
  wrap.appendChild(sidebar);
  wrap.appendChild(rightInd);

  const update = () => {
    const maxScroll = sidebar.scrollWidth - sidebar.clientWidth;
    const hasOverflow = maxScroll > 2;
    leftInd.classList.toggle("u-hidden", !hasOverflow || sidebar.scrollLeft <= 2);
    rightInd.classList.toggle(
      "u-hidden",
      !hasOverflow || sidebar.scrollLeft >= maxScroll - 2,
    );
  };

  updateMobileSettingsTabIndicators = update;

  sidebar.addEventListener("scroll", update, { passive: true });
  window.addEventListener("resize", update, { passive: true });
  if (typeof ResizeObserver === "function") {
    const ro = new ResizeObserver(update);
    ro.observe(sidebar);
  }
  requestAnimationFrame(update);
}

export function openSettingsModal(initialTab = "sources") {
  switchSettingsTab(initialTab);
  document.getElementById("settingsOverlay")?.classList.add("active");
  if (typeof updateMobileSettingsTabIndicators === "function") {
    requestAnimationFrame(updateMobileSettingsTabIndicators);
  }
}

export function switchSettingsTab(tabName) {
  document.querySelectorAll(".settings-nav-item").forEach((btn) => {
    const isActive = btn.dataset.tab === tabName;
    btn.classList.toggle("active", isActive);
    btn.setAttribute("aria-selected", isActive ? "true" : "false");
  });

  document
    .querySelectorAll(".settings-tab-pane")
    .forEach((pane) => pane.classList.remove("active"));
  if (tabName === "sources") {
    document.getElementById("tabPaneSources").classList.add("active");
  } else if (tabName === "channels") {
    document.getElementById("tabPaneChannels").classList.add("active");
    invalidateChannelOrderCache();
    loadChannelOrderSourcesDropdown();
    loadChannelSortPresetsDropdown();
    renderChannelOrderList();
  } else if (tabName === "logos") {
    document.getElementById("tabPaneLogos").classList.add("active");
    loadChannelLogosTab();
  } else if (tabName === "tmdb") {
    document.getElementById("tabPaneTmdb").classList.add("active");
    loadTmdbSettings();
  } else if (tabName === "trakt") {
    document.getElementById("tabPaneTrakt").classList.add("active");
    loadTraktSettingsTab();
  } else if (tabName === "google") {
    document.getElementById("tabPaneGoogle").classList.add("active");
    loadGoogleSettingsTab();
  } else if (tabName === "export") {
    document.getElementById("tabPaneExport").classList.add("active");
    updateCacheSectionStats();
    updateDatabaseStats();
  } else if (tabName === "about") {
    document.getElementById("tabPaneAbout").classList.add("active");
    loadAboutTab();
  }

  if (isAndroid()) {
    const activeNav = document.querySelector(`.settings-nav-item[data-tab="${tabName}"]`);
    if (activeNav && typeof activeNav.scrollIntoView === "function") {
      activeNav.scrollIntoView({ behavior: "smooth", inline: "center", block: "nearest" });
    }
    const contentArea = document.querySelector("#settingsOverlay .settings-content-area");
    if (contentArea) {
      contentArea.scrollTop = 0;
    }
    if (typeof updateMobileSettingsTabIndicators === "function") {
      requestAnimationFrame(updateMobileSettingsTabIndicators);
      setTimeout(updateMobileSettingsTabIndicators, 260);
    }
  }
}

function desktopDownloadText(fileName, mimeType, content) {
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = fileName;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  URL.revokeObjectURL(url);
}

async function applyImportedSettingsJson(text, fileName = "") {
  const backup = JSON.parse(text);
  if (!backup || typeof backup !== "object" || Array.isArray(backup)) {
    throw new Error("Érvénytelen biztonsági mentés formátum.");
  }

  const counts = summarizeSettingsBackup(backup);
  const options = await showRestoreOptionsModal({
    mode: "full",
    sourceLabel: fileName || t("restore_source_local_file"),
    timestamp: counts.exportedAt || "",
    counts,
  });
  if (!options) {
    setExportImportStatus(
      "settingsDataStatus",
      t("restore_cancelled"),
      "info",
    );
    return;
  }

  setExportImportStatus(
    "settingsDataStatus",
    t("status_importing"),
    "loading",
  );
  await invoke("import_settings", { backup, options });
  setExportImportStatus(
    "settingsDataStatus",
    t("alert_import_success"),
    "success",
  );
  await showAlert(t("alert_success_title"), t("alert_import_success"));

  const touchedChannelsOrSources =
    options.sources ||
    options.channelData ||
    options.logoUrls ||
    options.favoriteChannels;
  if (touchedChannelsOrSources) {
    clearChannelLogoPreviewCache();
    invalidateChannelOrderCache();
    invalidateEpgSourceCache();
    await refreshSourcesFromDb();
  }
  if (options.favoriteProgrammes) {
    setFavoritesList(await invoke("get_favorites"));
    refreshFavoritesModalIfOpen();
  }
  if (options.appSettings) {
    state.settings = await invoke("get_settings");
    if (isAndroid()) {
      state.currentLayout = "vertical";
    }
    await setLanguage(state.settings.language || "hungarian", {
      persist: false,
      notify: true,
    });
  }
  if (touchedChannelsOrSources || options.favoriteProgrammes || options.appSettings) {
    await fetchEPG({ forceReload: true });
  }
  if (touchedChannelsOrSources) {
    await renderChannelOrderList();
  }
  if (options.logoUrls || options.sources) {
    ensureRestoredLogosCached();
  }
}

function initSettingsExportHandlers() {
  const navItems = Array.from(document.querySelectorAll(".settings-nav-item"));
  navItems.forEach((item, idx) => {
    item.onclick = () => switchSettingsTab(item.dataset.tab);
    item.onkeydown = (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        switchSettingsTab(item.dataset.tab);
      } else if (e.key === "ArrowDown" || e.key === "ArrowRight") {
        e.preventDefault();
        const next = navItems[(idx + 1) % navItems.length];
        next?.focus();
        if (next) switchSettingsTab(next.dataset.tab);
      } else if (e.key === "ArrowUp" || e.key === "ArrowLeft") {
        e.preventDefault();
        const prev = navItems[(idx - 1 + navItems.length) % navItems.length];
        prev?.focus();
        if (prev) switchSettingsTab(prev.dataset.tab);
      }
    };
  });

  const exportSettingsBtn = document.getElementById("exportSettingsBtn");
  const omitSourceUrlsCb = document.getElementById("exportOmitSourceUrlsCheckbox");
  const settingsFileName = () => `epg-viewer-settings-${new Date().toISOString().slice(0, 10)}.json`;

  exportSettingsBtn.onclick = async () => {
    try {
      setExportImportStatus(
        "settingsDataStatus",
        t("status_exporting"),
        "loading",
      );
      const omitSourceUrls = Boolean(omitSourceUrlsCb && omitSourceUrlsCb.checked);
      const backup = await invoke("export_settings", { omitSourceUrls });
      const json = JSON.stringify(backup, null, 2);
      const res = await saveExportedText({
        isAndroidPlatform: isAndroid(),
        fileName: settingsFileName(),
        mimeType: "application/json",
        content: json,
        safSave: safSaveTextFile,
        desktopDownload: desktopDownloadText,
      });
      if (res.cancelled) {
        setExportImportStatus(
          "settingsDataStatus",
          t("mobile_export_cancelled"),
          "info",
        );
      } else {
        setExportImportStatus(
          "settingsDataStatus",
          t("alert_export_success"),
          "success",
        );
      }
    } catch (err) {
      setExportImportStatus(
        "settingsDataStatus",
        t("alert_export_error"),
        "error",
      );
      await showAlert(
        t("alert_error_title"),
        t("alert_export_error") + ": " + err,
      );
    }
  };

  if (isAndroid() && exportSettingsBtn.parentNode) {
    const shareSettingsBtn = document.createElement("button");
    shareSettingsBtn.type = "button";
    shareSettingsBtn.id = "shareSettingsBtn";
    shareSettingsBtn.className = "btn btn-green";
    shareSettingsBtn.innerHTML = `${iconHtml("external-link", 15)} <span id="shareSettingsBtnLabel" data-i18n="mobile_share_btn">${t("mobile_share_btn")}</span>`;
    shareSettingsBtn.onclick = async () => {
      try {
        setExportImportStatus("settingsDataStatus", t("status_exporting"), "loading");
        const omitSourceUrls = Boolean(omitSourceUrlsCb && omitSourceUrlsCb.checked);
        const backup = await invoke("export_settings", { omitSourceUrls });
        await shareTextFile(settingsFileName(), "application/json", JSON.stringify(backup, null, 2));
        setExportImportStatus("settingsDataStatus", t("alert_export_success"), "success");
      } catch (err) {
        setExportImportStatus("settingsDataStatus", t("alert_export_error"), "error");
        await showAlert(t("alert_error_title"), t("alert_export_error") + ": " + err);
      }
    };
    const statusEl = document.getElementById("settingsDataStatus");
    if (statusEl && statusEl.parentNode === exportSettingsBtn.parentNode) {
      exportSettingsBtn.parentNode.insertBefore(shareSettingsBtn, statusEl);
    } else {
      exportSettingsBtn.parentNode.appendChild(shareSettingsBtn);
    }
  }

  const importSettingsLabel = document.getElementById("importSettingsLabel");
  if (isAndroid() && importSettingsLabel) {
    importSettingsLabel.addEventListener("click", async (e) => {
      e.preventDefault();
      try {
        const res = await readImportedText({
          safRead: safReadTextFile,
          mimeTypes: ["application/json", "text/plain", "*/*"],
        });
        if (res.cancelled) return;
        await applyImportedSettingsJson(res.content, res.name);
      } catch (err) {
        setExportImportStatus("settingsDataStatus", t("alert_import_error"), "error");
        await showAlert(t("alert_error_title"), t("alert_import_error") + ": " + err);
      }
    });
  }

  document.getElementById("importSettingsInput").onchange = async (e) => {
    const file = e.target.files[0];
    if (!file) return;
    try {
      const text = await file.text();
      await applyImportedSettingsJson(text, file.name);
    } catch (err) {
      setExportImportStatus(
        "settingsDataStatus",
        t("alert_import_error"),
        "error",
      );
      await showAlert(
        t("alert_error_title"),
        t("alert_import_error") + ": " + err,
      );
    }
    e.target.value = "";
  };
}

function parseCsvLine(line, delimiter = ",") {
  const result = [];
  let cur = "";
  let inQuotes = false;
  for (let i = 0; i < line.length; i++) {
    const char = line[i];
    if (char === '"') {
      if (inQuotes && line[i + 1] === '"') {
        cur += '"';
        i++;
      } else {
        inQuotes = !inQuotes;
      }
    } else if (char === delimiter && !inQuotes) {
      result.push(cur);
      cur = "";
    } else {
      cur += char;
    }
  }
  result.push(cur);
  return result;
}

function parseCsvRows(text) {
  // Normalize CRLF to LF
  const clean = text.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  const rawLines = clean.split("\n");
  const lines = [];
  let acc = "";
  let inQuotes = false;

  for (const rawLine of rawLines) {
    if (!inQuotes) {
      acc = rawLine;
    } else {
      acc += "\n" + rawLine;
    }
    // Walk the raw line character-by-character to track quote state correctly,
    // skipping escaped pairs ("") so they never flip the in-quotes flag.
    for (let i = 0; i < rawLine.length; i++) {
      if (rawLine[i] === '"') {
        if (inQuotes && rawLine[i + 1] === '"') {
          i++; // skip escaped quote pair
        } else {
          inQuotes = !inQuotes;
        }
      }
    }
    if (!inQuotes && acc.trim()) {
      lines.push(acc);
      acc = "";
    }
  }
  if (acc.trim()) {
    lines.push(acc);
  }
  if (lines.length === 0) return [];

  // Detect delimiter: comma or semicolon based on first line
  const firstLine = lines[0];
  const delimiter =
    (firstLine.match(/;/g) || []).length > (firstLine.match(/,/g) || []).length
      ? ";"
      : ",";

  const headers = parseCsvLine(lines[0], delimiter).map((h) =>
    h
      .trim()
      .replace(/^[\uFEFF]/, "")
      .toLowerCase(),
  );

  const rows = [];
  for (let i = 1; i < lines.length; i++) {
    const cols = parseCsvLine(lines[i], delimiter);
    const obj = {};
    headers.forEach((h, idx) => {
      obj[h] = cols[idx] !== undefined ? cols[idx].trim() : "";
    });
    rows.push(obj);
  }
  return rows;
}

async function buildChannelExportCsv() {
  const exportData = await invoke("export_channel_data");
  const channels = exportData.channels || [];

  const headers = [
    "source_id",
    "source_name",
    "source_url",
    "channel_id",
    "channel_name",
    "favorite",
    "hidden",
    "channel_position",
    "custom_icon_url",
    "custom_name",
  ];

  const csvRows = [headers.join(";")];
  for (const ch of channels) {
    const row = [
      escapeCsvField(ch.sourceId || ""),
      escapeCsvField(ch.sourceName || ""),
      escapeCsvField(ch.sourceUrl || ""),
      escapeCsvField(ch.channelId || ""),
      escapeCsvField(ch.channelName || ""),
      escapeCsvField(ch.isFavorite ? 1 : 0),
      escapeCsvField(ch.isHidden ? 1 : 0),
      escapeCsvField(
        ch.position !== null && ch.position !== undefined ? ch.position : "",
      ),
      escapeCsvField(ch.customIcon || ""),
      escapeCsvField(ch.customName || ""),
    ];
    csvRows.push(row.join(";"));
  }

  return "\uFEFF" + csvRows.join("\r\n");
}

async function applyImportedChannelText(text, fileName = "") {
  let channels = [];

  // Support both CSV and legacy JSON fallback
  if (
    fileName.toLowerCase().endsWith(".json") ||
    text.trim().startsWith("{")
  ) {
    const parsed = JSON.parse(text);
    channels = parsed.channels || [];
  } else {
    const rows = parseCsvRows(text);
    channels = rows.map((r) => {
      const favVal = (
        r["favorite"] ||
        r["is_favorite"] ||
        r["isfavorite"] ||
        "0"
      ).trim();
      const hidVal = (
        r["hidden"] ||
        r["is_hidden"] ||
        r["ishidden"] ||
        "0"
      ).trim();
      const posVal = (r["channel_position"] || r["position"] || "").trim();

      const sourceId = unescapeCsvFormula(r["source_id"] || r["sourceid"] || "");
      const channelId = unescapeCsvFormula(r["channel_id"] || r["channelid"] || "");

      const customIcon = unescapeCsvFormula(
        r["custom_icon_url"] || r["custom_icon"] || r["customicon"] || "",
      );
      const customName = unescapeCsvFormula(r["custom_name"] || r["customname"] || "");

      return {
        sourceId,
        sourceName: unescapeCsvFormula(r["source_name"] || r["sourcename"] || ""),
        sourceUrl: unescapeCsvFormula(r["source_url"] || r["sourceurl"] || ""),
        channelId,
        channelName: unescapeCsvFormula(r["channel_name"] || r["channelname"] || ""),
        isFavorite: favVal === "1" || favVal.toLowerCase() === "true" ? 1 : 0,
        isHidden: hidVal === "1" || hidVal.toLowerCase() === "true" ? 1 : 0,
        position:
          posVal !== "" && !isNaN(parseInt(posVal, 10))
            ? parseInt(posVal, 10)
            : null,
        customIcon: customIcon || null,
        customName: customName || null,
      };
    });
  }

  const counts = summarizeChannelDataImport(channels);
  const options = await showRestoreOptionsModal({
    mode: "channels",
    sourceLabel: fileName || t("restore_source_channel_file"),
    counts,
  });
  if (!options) {
    setExportImportStatus(
      "channelDataStatus",
      t("restore_cancelled"),
      "info",
    );
    return;
  }

  setExportImportStatus(
    "channelDataStatus",
    t("status_importing"),
    "loading",
  );
  await invoke("import_channel_data", {
    data: {
      version: 1,
      exportedAt: new Date().toISOString(),
      channels,
    },
    options,
  });
  setExportImportStatus(
    "channelDataStatus",
    t("alert_channel_import_success"),
    "success",
  );
  await showAlert(
    t("alert_success_title"),
    t("alert_channel_import_success"),
  );
  clearChannelLogoPreviewCache();
  invalidateChannelOrderCache();
  invalidateEpgSourceCache();
  await refreshSourcesFromDb();
  await fetchEPG({ forceReload: true });
  await renderChannelOrderList();
  if (options.logoUrls) {
    ensureRestoredLogosCached();
  }
}

function initChannelExportImportHandlers() {
  const exportChBtn = document.getElementById("exportChannelDataBtn");
  const channelFileName = () => `epg-channels-${new Date().toISOString().slice(0, 10)}.csv`;

  exportChBtn.onclick = async () => {
    try {
      setExportImportStatus(
        "channelDataStatus",
        t("status_exporting"),
        "loading",
      );
      const csvString = await buildChannelExportCsv();
      const res = await saveExportedText({
        isAndroidPlatform: isAndroid(),
        fileName: channelFileName(),
        mimeType: "text/csv;charset=utf-8;",
        content: csvString,
        safSave: safSaveTextFile,
        desktopDownload: desktopDownloadText,
      });
      if (res.cancelled) {
        setExportImportStatus(
          "channelDataStatus",
          t("mobile_export_cancelled"),
          "info",
        );
      } else {
        setExportImportStatus(
          "channelDataStatus",
          t("alert_export_success"),
          "success",
        );
      }
    } catch (err) {
      setExportImportStatus(
        "channelDataStatus",
        t("alert_channel_export_error"),
        "error",
      );
      await showAlert(
        t("alert_error_title"),
        t("alert_channel_export_error") + ": " + err,
      );
    }
  };

  if (isAndroid() && exportChBtn.parentNode) {
    const shareChBtn = document.createElement("button");
    shareChBtn.type = "button";
    shareChBtn.id = "shareChannelDataBtn";
    shareChBtn.className = "btn btn-green";
    shareChBtn.innerHTML = `${iconHtml("external-link", 15)} <span id="shareChannelDataBtnLabel" data-i18n="mobile_share_btn">${t("mobile_share_btn")}</span>`;
    shareChBtn.onclick = async () => {
      try {
        setExportImportStatus("channelDataStatus", t("status_exporting"), "loading");
        const csvString = await buildChannelExportCsv();
        await shareTextFile(channelFileName(), "text/csv", csvString);
        setExportImportStatus("channelDataStatus", t("alert_export_success"), "success");
      } catch (err) {
        setExportImportStatus("channelDataStatus", t("alert_channel_export_error"), "error");
        await showAlert(t("alert_error_title"), t("alert_channel_export_error") + ": " + err);
      }
    };
    const statusEl = document.getElementById("channelDataStatus");
    if (statusEl && statusEl.parentNode === exportChBtn.parentNode) {
      exportChBtn.parentNode.insertBefore(shareChBtn, statusEl);
    } else {
      exportChBtn.parentNode.appendChild(shareChBtn);
    }
  }

  const importChLabel = document.getElementById("importChannelDataLabel");
  if (isAndroid() && importChLabel) {
    importChLabel.addEventListener("click", async (e) => {
      e.preventDefault();
      try {
        const res = await readImportedText({
          safRead: safReadTextFile,
          mimeTypes: ["text/csv", "text/comma-separated-values", "application/json", "text/plain", "*/*"],
        });
        if (res.cancelled) return;
        await applyImportedChannelText(res.content, res.name);
      } catch (err) {
        setExportImportStatus("channelDataStatus", t("alert_channel_import_error"), "error");
        await showAlert(t("alert_error_title"), t("alert_channel_import_error") + ": " + err);
      }
    });
  }

  document.getElementById("importChannelDataInput").onchange = async (e) => {
    const file = e.target.files[0];
    if (!file) return;
    try {
      const text = await file.text();
      await applyImportedChannelText(text, file.name);
    } catch (err) {
      setExportImportStatus(
        "channelDataStatus",
        t("alert_channel_import_error"),
        "error",
      );
      await showAlert(
        t("alert_error_title"),
        t("alert_channel_import_error") + ": " + err,
      );
    }
    e.target.value = "";
  };
}

// ============================================================================
// Cache Management (ZIP Export / Import, Clear Logos & Posters)
// ============================================================================

export async function updateCacheSectionStats() {
  const logosCountEl = document.getElementById("cacheStatLogosCount");
  const logosSizeEl = document.getElementById("cacheStatLogosSize");
  const postersCountEl = document.getElementById("cacheStatPostersCount");
  const postersSizeEl = document.getElementById("cacheStatPostersSize");
  const totalSizeEl = document.getElementById("cacheStatTotalSize");

  if (!logosCountEl) return;

  try {
    const stats = await invoke("get_image_cache_stats");
    logosCountEl.textContent = stats.logoCount;
    logosSizeEl.textContent = `(${formatByteSize(stats.logoBytes)})`;
    postersCountEl.textContent = stats.posterCount;
    postersSizeEl.textContent = `(${formatByteSize(stats.posterBytes)})`;
    totalSizeEl.textContent = formatByteSize(stats.totalBytes);
  } catch (err) {
    console.error("Hiba a gyorsítótár statisztikák lekérésekor:", err);
  }
}

function initCacheClearHandlers() {
document.getElementById("clearLogoCacheBtn").onclick = async () => {
  const confirmed = await showConfirm(
    t("btn_clear_logo_cache"),
    t("confirm_clear_logo_cache"),
  );
  if (!confirmed) return;

  try {
    setExportImportStatus("cacheDataStatus", t("status_deleting"), "loading");
    await invoke("clear_logo_cache");
    clearChannelLogoPreviewCache();
    invalidateChannelOrderCache();
    invalidateEpgSourceCache();
    setExportImportStatus("cacheDataStatus", t("alert_cache_cleared"), "success");
    await updateCacheSectionStats();
    await updateDatabaseStats();
    await showAlert(t("alert_success_title"), t("alert_cache_cleared"));
    await fetchEPG({ forceReload: true });
  } catch (err) {
    setExportImportStatus("cacheDataStatus", String(err), "error");
    await showAlert(t("alert_error_title"), String(err));
  }
};

document.getElementById("clearPosterCacheBtn").onclick = async () => {
  const confirmed = await showConfirm(
    t("btn_clear_poster_cache"),
    t("confirm_clear_poster_cache"),
  );
  if (!confirmed) return;

  try {
    setExportImportStatus("cacheDataStatus", t("status_deleting"), "loading");
    await invoke("clear_poster_cache");
    clearTraktImageCaches();
    clearTmdbPosterMemoryCache();
    setExportImportStatus("cacheDataStatus", t("alert_cache_cleared"), "success");
    await updateCacheSectionStats();
    await updateDatabaseStats();
    await showAlert(t("alert_success_title"), t("alert_cache_cleared"));
  } catch (err) {
    setExportImportStatus("cacheDataStatus", String(err), "error");
    await showAlert(t("alert_error_title"), String(err));
  }
};

document.getElementById("clearAllCacheBtn").onclick = async () => {
  const confirmed = await showConfirm(
    t("btn_clear_all_cache"),
    t("confirm_clear_all_cache"),
  );
  if (!confirmed) return;

  try {
    setExportImportStatus("cacheDataStatus", t("status_deleting"), "loading");
    await invoke("clear_all_image_cache");
    clearChannelLogoPreviewCache();
    clearTraktImageCaches();
    clearTmdbPosterMemoryCache();
    invalidateChannelOrderCache();
    invalidateEpgSourceCache();
    setExportImportStatus("cacheDataStatus", t("alert_cache_cleared"), "success");
    await updateCacheSectionStats();
    await updateDatabaseStats();
    await showAlert(t("alert_success_title"), t("alert_cache_cleared"));
    await fetchEPG({ forceReload: true });
  } catch (err) {
    setExportImportStatus("cacheDataStatus", String(err), "error");
    await showAlert(t("alert_error_title"), String(err));
  }
};
}

export async function updateDatabaseStats() {
  const epgEl = document.getElementById("dbStatEpgSize");
  const imgEl = document.getElementById("dbStatImagesSize");
  const recEl = document.getElementById("dbStatReclaimable");
  if (!epgEl) return;

  try {
    const stats = await invoke("get_database_stats");
    epgEl.textContent = formatByteSize(stats.epgDbBytes);
    imgEl.textContent = formatByteSize(stats.imagesDbBytes);
    const expiredTotal =
      (stats.expiredHttpCacheRows || 0) +
      (stats.expiredTmdbNegativeRows || 0) +
      (stats.orphanedImageRows || 0);
    recEl.textContent =
      expiredTotal > 0
        ? `${formatByteSize(stats.freelistBytes)} (+${expiredTotal})`
        : formatByteSize(stats.freelistBytes);
  } catch (err) {
    console.error("Hiba az adatbázis statisztikák lekérésekor:", err);
  }
}

export function closeSettingsModal() {
  const overlay = document.getElementById("settingsOverlay");
  if (overlay) overlay.classList.remove("active");
  if (state.settingsEpgDirty) {
    state.settingsEpgDirty = false;
    fetchEPG({ forceReload: true });
  }
}

export function initSettings() {
  initMobileSettingsTabScrollIndicators();
  initSettingsExportHandlers();
  initChannelExportImportHandlers();
  initCacheClearHandlers();
  initUpdater();

  const maintainDatabaseBtn = document.getElementById("maintainDatabaseBtn");
  if (maintainDatabaseBtn) {
    maintainDatabaseBtn.onclick = async () => {
      const confirmed = await showConfirm(
        t("db_maintenance_title"),
        t("confirm_maintain_database"),
      );
      if (!confirmed) return;

      maintainDatabaseBtn.disabled = true;
      if (isAndroid()) {
        setSyncWakeLock(true).catch(() => {});
      }
      try {
        setExportImportStatus(
          "dbMaintenanceStatus",
          t("db_maintenance_running"),
          "loading",
        );
        const res = await invoke("maintain_database");
        const prunedCount =
          (res.prunedHttpCache || 0) +
          (res.prunedTmdbNegatives || 0) +
          (res.prunedOrphanImages || 0);
        const msg = t("db_maintenance_done")
          .replace("{before}", formatByteSize(res.beforeBytes))
          .replace("{after}", formatByteSize(res.afterBytes))
          .replace("{freed}", formatByteSize(res.freedBytes))
          .replace("{pruned}", String(prunedCount));
        setExportImportStatus("dbMaintenanceStatus", msg, "success");
        await showAlert(t("alert_success_title"), msg);
        await updateDatabaseStats();
        await updateCacheSectionStats();
      } catch (err) {
        setExportImportStatus("dbMaintenanceStatus", String(err), "error");
        await showAlert(t("alert_error_title"), String(err));
      } finally {
        maintainDatabaseBtn.disabled = false;
        if (isAndroid()) {
          setSyncWakeLock(false).catch(() => {});
        }
      }
    };
  }

  addLanguageChangeListener(() => {
    const shareChLbl = document.getElementById("shareChannelDataBtnLabel");
    if (shareChLbl) shareChLbl.textContent = t("mobile_share_btn");
    const shareSetLbl = document.getElementById("shareSettingsBtnLabel");
    if (shareSetLbl) shareSetLbl.textContent = t("mobile_share_btn");
    if (typeof updateMobileSettingsTabIndicators === "function") {
      requestAnimationFrame(updateMobileSettingsTabIndicators);
    }
  });

  document.getElementById("settingsBtn").onclick = () => {
    openSettingsModal("sources");
  };

  document.getElementById("settingsClose").onclick = () => {
    closeSettingsModal();
  };

  document.getElementById("languageSelect").onchange = (e) => {
    setLanguage(e.target.value);
  };
}
