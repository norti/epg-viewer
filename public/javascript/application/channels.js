import { state, invoke, LOCALE_COMPARE_OPTIONS } from "./state.js";
import { t, getCurrentLang, addLanguageChangeListener } from "./i18n.js";
import { isAndroid, setSyncWakeLock } from "./platform.js";
import { Icons } from "../utils/icons.js";
import { SearchUtils } from "../utils/search.js";
import {
  iconHtml,
  fuzzySearchMatch,
  showConfirm,
  showAlert,
  showPrompt,
  openLogoSearchModal,
  escapeHtml,
  appendSafeImage,
  formatByteSize,
  setExportImportStatus,
  attachLiveSearchInput,
} from "./ui.js";
import {
  updateHeaderSortDropdown,
  applyActiveSortToEpgChannels,
  fetchEPG,
  renderEPG,
  invalidateEpgSourceCache,
} from "./epg.js";

export async function openMissingLogosModal(sourceId, onStatsChanged) {
  const modal = document.getElementById("missingLogosModal");
  const closeBtn = document.getElementById("missingLogosClose");
  const searchInput = document.getElementById("missingLogosSearchInput");
  const clearBtn = document.getElementById("missingLogosClearSearchBtn");
  const listEl = document.getElementById("missingLogosList");
  const countBadge = document.getElementById("missingLogosCountBadge");

  if (!modal || !listEl) return;

  modal.classList.remove("u-hidden");
  modal.classList.add("active");
  if (searchInput) searchInput.value = "";
  if (clearBtn) clearBtn.classList.add("u-hidden");
  if (countBadge) countBadge.textContent = "…";
  listEl.innerHTML = `<div class="missing-logos-empty"><span class="spinner-small"></span><span>${escapeHtml(t("missing_logos_loading"))}</span></div>`;

  let items = [];
  let isClosed = false;
  let missingSearchCtrl = null;
  const PAGE_SIZE = 80;
  let activeFiltered = [];
  let renderedCount = 0;

  const updateCountBadge = () => {
    if (!countBadge) return;
    const total = items.length;
    const assigned = items.filter((it) => !!it.selectedUrl).length;
    if (assigned > 0) {
      countBadge.textContent = t("missing_logos_assigned_count", {
        assigned,
        total,
      });
    } else {
      countBadge.textContent = String(total);
    }
  };

  const renderPreview = (previewEl, item) => {
    if (!previewEl) return;
    previewEl.innerHTML = "";
    if (item.loadingPreview) {
      previewEl.innerHTML = '<span class="spinner-small"></span>';
      return;
    }
    const imgSrc = item.cachedData || item.selectedUrl;
    if (imgSrc) {
      appendSafeImage(previewEl, imgSrc, { onErrorMode: "errSpan" });
    } else {
      const tvSvg = Icons
        ? Icons.get("device-tv", { size: 18 })
        : "TV";
      previewEl.innerHTML = `<span class="logo-preview-placeholder">${tvSvg}</span>`;
    }
  };

  const syncEpgChannelLogo = (item, logoUrl, cachedData) => {
    invalidateChannelOrderCache(item.sourceId);
    invalidateEpgSourceCache(item.sourceId);
    if (!state.epgData || !state.epgData.channels) return;
    const matchesChannel = (c) =>
      (c.sourceId
        ? c.sourceId === item.sourceId
        : state.currentSourceId === item.sourceId) &&
      (c.id === item.id || c.id === `${item.sourceId}::${item.id}`);

    let touched = false;
    state.epgData.channels.forEach((liveCh) => {
      if (matchesChannel(liveCh)) {
        liveCh.customIcon = logoUrl;
        liveCh.cachedIcon = cachedData || null;
        liveCh.iconFailed = false;
        touched = true;
      }
    });
    if (state.epgData.rawChannels) {
      state.epgData.rawChannels.forEach((rawCh) => {
        if (matchesChannel(rawCh)) {
          rawCh.customIcon = logoUrl;
          rawCh.cachedIcon = cachedData || null;
          rawCh.iconFailed = false;
        }
      });
    }
    if (touched) {
      renderEPG({ preserveScroll: true });
    }
  };

  const createMissingLogoRow = (item) => {
    const row = document.createElement("div");
    row.className = `missing-logo-item${item.selectedUrl ? " is-assigned" : ""}`;
    row.dataset.key = item.key;

    row.innerHTML = `
      <div class="missing-logo-preview"></div>
      <div class="missing-logo-info">
        <div class="missing-logo-header-line">
          <span class="missing-logo-name" title="${escapeHtml(item.name)}">${escapeHtml(item.name)}</span>
          <span class="channel-order-source-badge" title="${escapeHtml(item.sourceName)}">${escapeHtml(item.sourceName)}</span>
        </div>
        <div class="missing-logo-url${item.selectedUrl ? "" : " u-hidden"}" title="${escapeHtml(item.selectedUrl || "")}">${escapeHtml(item.selectedUrl || "")}</div>
      </div>
      <div class="missing-logo-actions">
        <button type="button" class="btn btn-blue btn-icon-only btn-missing-logo-search" title="${escapeHtml(t("btn_search_logo_title"))}">${iconHtml("photo-search", 15)}</button>
      </div>
    `;

    const previewEl = row.querySelector(".missing-logo-preview");
    const urlEl = row.querySelector(".missing-logo-url");
    const searchBtn = row.querySelector(".btn-missing-logo-search");

    renderPreview(previewEl, item);

    searchBtn.onclick = async (e) => {
      e.stopPropagation();
      const selectedUrl = await openLogoSearchModal(
        item.name,
        item.countryCode || "HU",
      );
      if (!selectedUrl || isClosed) return;

      searchBtn.disabled = true;
      let savedUrl = selectedUrl;
      try {
        const norm = await invoke("set_channel_logo", {
          sourceId: item.sourceId,
          channelId: item.id,
          logoUrl: selectedUrl,
        });
        if (typeof norm === "string" && norm) {
          savedUrl = norm;
        }
      } catch (err) {
        searchBtn.disabled = false;
        await showAlert(t("alert_error_title"), String(err));
        return;
      }
      searchBtn.disabled = false;

      item.selectedUrl = savedUrl;
      item.cachedData = null;
      item.loadingPreview = true;

      row.classList.add("is-assigned");
      if (urlEl) {
        urlEl.textContent = savedUrl;
        urlEl.title = savedUrl;
        urlEl.classList.remove("u-hidden");
      }
      renderPreview(previewEl, item);
      updateCountBadge();

      syncEpgChannelLogo(item, savedUrl, null);
      if (typeof onStatsChanged === "function") {
        onStatsChanged();
      }

      try {
        const dataUri = await invoke("cache_logo", { url: savedUrl });
        if (item.selectedUrl !== savedUrl) return;
        item.cachedData = dataUri || null;
        item.loadingPreview = false;
        if (!isClosed && previewEl.isConnected) {
          renderPreview(previewEl, item);
        }
        syncEpgChannelLogo(item, savedUrl, item.cachedData);
      } catch (_) {
        if (item.selectedUrl !== savedUrl) return;
        item.loadingPreview = false;
        if (!isClosed && previewEl.isConnected) {
          renderPreview(previewEl, item);
        }
      }
    };

    return row;
  };

  const appendNextChunk = () => {
    if (renderedCount >= activeFiltered.length) return;
    const sliceEnd = Math.min(activeFiltered.length, renderedCount + PAGE_SIZE);
    const frag = document.createDocumentFragment();
    for (let i = renderedCount; i < sliceEnd; i++) {
      frag.appendChild(createMissingLogoRow(activeFiltered[i]));
    }
    listEl.appendChild(frag);
    renderedCount = sliceEnd;
  };

  listEl.onscroll = () => {
    if (renderedCount >= activeFiltered.length) return;
    if (listEl.scrollTop + listEl.clientHeight >= listEl.scrollHeight - 160) {
      appendNextChunk();
    }
  };

  const renderList = () => {
    const query = searchInput ? searchInput.value.trim() : "";
    const preparedQuery =
      query && SearchUtils ? SearchUtils.prepareQuery(query) : null;

    activeFiltered = items.filter((item) => {
      if (!query) return true;
      if (preparedQuery) {
        return (
          SearchUtils.matchPrepared(item.name, preparedQuery) ||
          SearchUtils.matchPrepared(item.sourceName, preparedQuery)
        );
      }
      return (
        fuzzySearchMatch(item.name, query) ||
        fuzzySearchMatch(item.sourceName, query)
      );
    });

    listEl.innerHTML = "";
    listEl.scrollTop = 0;
    renderedCount = 0;

    if (items.length === 0) {
      listEl.innerHTML = `<div class="missing-logos-empty">${escapeHtml(t("logos_no_missing"))}</div>`;
      return;
    }

    if (activeFiltered.length === 0) {
      listEl.innerHTML = `<div class="missing-logos-empty">${escapeHtml(t("no_channels_match_filter"))}</div>`;
      return;
    }

    appendNextChunk();
  };

  const closeModal = () => {
    if (isClosed) return;
    isClosed = true;
    listEl.onscroll = null;
    modal.classList.add("u-hidden");
    modal.classList.remove("active");
    modal.onclick = null;
    if (closeBtn) closeBtn.onclick = null;
    if (missingSearchCtrl) missingSearchCtrl.destroy();
    if (searchInput) {
      searchInput.oninput = null;
      searchInput.onkeydown = null;
    }
    if (clearBtn) clearBtn.onclick = null;
    document.removeEventListener("keydown", onKeyDown);
  };

  const onKeyDown = (e) => {
    if (e.key !== "Escape") return;
    const logoSearchModal = document.getElementById("logoSearchModal");
    if (logoSearchModal && logoSearchModal.classList.contains("active")) return;
    closeModal();
  };

  modal.onclick = (e) => {
    if (e.target === modal) {
      e.stopPropagation();
      closeModal();
    }
  };
  if (closeBtn) closeBtn.onclick = closeModal;
  if (searchInput) {
    missingSearchCtrl = attachLiveSearchInput({
      input: searchInput,
      clearBtn,
      debounceMs: 150,
      onFilter: () => renderList(),
    });
  }
  document.addEventListener("keydown", onKeyDown);

  try {
    const missingChannels = await invoke("get_missing_logo_channels", {
      sourceId,
    });
    if (isClosed) return;
    items = (missingChannels || []).map((ch) => {
      const srcObj = state.sources.find((s) => s.id === ch.sourceId);
      const sourceName = srcObj ? srcObj.name : ch.sourceName || ch.sourceId;
      const countryCode =
        ch.countryCode || (srcObj ? srcObj.countryCode : null) || "HU";
      return {
        key: `${ch.sourceId}::${ch.id}`,
        id: ch.id,
        sourceId: ch.sourceId,
        name: ch.name,
        sourceName,
        countryCode,
        selectedUrl: "",
        cachedData: null,
        loadingPreview: false,
      };
    });
    updateCountBadge();
    renderList();
  } catch (err) {
    if (isClosed) return;
    if (countBadge) countBadge.textContent = "0";
    listEl.innerHTML = `<div class="missing-logos-empty">${escapeHtml(t("logo_search_error") + " " + err)}</div>`;
  }
}

let isAutoMatchRunning = false;
let isLogoCachingRunning = false;
let activeLogosTabUpdateStats = null;

function isRateLimitedLogoHost(url) {
  try {
    const host = new URL(url).hostname.toLowerCase();
    return (
      host === "wikimedia.org" ||
      host.endsWith(".wikimedia.org") ||
      host === "wikipedia.org" ||
      host.endsWith(".wikipedia.org")
    );
  } catch (_) {
    return false;
  }
}

async function runHostAwareLogoQueue(
  groups,
  isRunningFn,
  workerFn,
  fastConcurrency = 4,
) {
  const fastQueue = [];
  const slowQueue = [];
  for (const g of groups) {
    if (isRateLimitedLogoHost(g.url)) {
      slowQueue.push(g);
    } else {
      fastQueue.push(g);
    }
  }

  let fastIdx = 0;
  let slowIdx = 0;
  let stopped = false;

  const runQueue = async (queue, getNextIdx, concurrency) => {
    const workers = [];
    const count = Math.min(concurrency, queue.length);
    for (let w = 0; w < count; w++) {
      workers.push(
        (async () => {
          while (true) {
            if (!isRunningFn()) {
              stopped = true;
              break;
            }
            const idx = getNextIdx();
            if (idx >= queue.length) break;
            await workerFn(queue[idx]);
          }
        })(),
      );
    }
    await Promise.all(workers);
  };

  await Promise.all([
    runQueue(fastQueue, () => fastIdx++, fastConcurrency),
    runQueue(slowQueue, () => slowIdx++, 1),
  ]);

  if (
    !isRunningFn() &&
    (fastIdx < fastQueue.length || slowIdx < slowQueue.length)
  ) {
    stopped = true;
  }
  return stopped;
}

export function refreshLogoStatsIfVisible() {
  if (
    typeof activeLogosTabUpdateStats === "function" &&
    document.getElementById("tabPaneLogos")?.classList.contains("active")
  ) {
    activeLogosTabUpdateStats().catch(() => {});
  }
}

function populateLogoSourceSelect(select) {
  const prevVal = select.value;
  select.innerHTML = "";

  const allOpt = document.createElement("option");
  allOpt.value = "__ALL_SOURCES__";
  allOpt.textContent = t("logo_source_all");
  select.appendChild(allOpt);

  state.sources.forEach((s) => {
    const opt = document.createElement("option");
    opt.value = s.id;
    opt.textContent = `${s.name} [${s.countryCode || "HU"}]`;
    select.appendChild(opt);
  });

  if (prevVal && Array.from(select.options).some((o) => o.value === prevVal)) {
    select.value = prevVal;
  } else if (state.currentSourceId && state.currentSourceId !== "__ALL_FAVORITES__") {
    select.value = state.currentSourceId;
  } else {
    select.value = "__ALL_SOURCES__";
  }
}

function countAffectedFailedChannels(groups) {
  const keys = new Set();
  for (const g of groups) {
    for (const ch of g.channels || []) {
      keys.add(`${ch.sourceId}::${ch.id}`);
    }
  }
  return keys.size;
}

function formatLogoSourceName(sid) {
  const srcObj = state.sources.find((s) => s.id === sid);
  return srcObj ? srcObj.name : sid;
}

function buildMatchedLogoPreviewCard(m) {
  const itemEl = document.createElement("div");
  itemEl.className = "logo-match-item";
  itemEl.innerHTML = `
    <div class="logo-match-thumb"></div>
    <div class="logo-match-info">
      <div class="logo-match-name" title="${escapeHtml(m.channelName)}">${escapeHtml(m.channelName)}</div>
      <div class="logo-match-source">${escapeHtml(m.sourceName)}</div>
    </div>
  `;
  appendSafeImage(
    itemEl.querySelector(".logo-match-thumb"),
    m.cachedData || m.logoUrl,
    { onErrorMode: "errText", lazy: true },
  );
  return itemEl;
}

function syncMatchedLogosIntoLiveEpg(matchedList) {
  if (!state.epgData || !state.epgData.channels || matchedList.length === 0) return;
  const matchesEpgChannel = (c, m) => {
    const sameSource =
      !m.sourceId ||
      (c.sourceId ? c.sourceId === m.sourceId : state.currentSourceId === m.sourceId);
    return (
      sameSource &&
      (c.id === m.channelId ||
        (m.sourceId && c.id === `${m.sourceId}::${m.channelId}`))
    );
  };
  const applyIcon = (ch, m) => {
    if (!ch) return;
    ch.customIcon = m.logoUrl;
    ch.cachedIcon = m.cachedData || null;
    ch.iconFailed = false;
  };
  matchedList.forEach((m) => {
    applyIcon(state.epgData.channels.find((c) => matchesEpgChannel(c, m)), m);
    if (state.epgData.rawChannels) {
      applyIcon(state.epgData.rawChannels.find((c) => matchesEpgChannel(c, m)), m);
    }
  });
  renderEPG();
}

export async function loadChannelLogosTab() {
  const select = document.getElementById("logoSourceSelect");
  const showMissingBtn = document.getElementById("showMissingLogosBtn");
  const cacheLogosBtn = document.getElementById("cacheSourceLogosBtn");
  const autoMatchBtn = document.getElementById("autoMatchLogosBtn");
  const clearLogoUrlsBtn = document.getElementById("clearSourceLogoUrlsBtn");
  const statsTotal = document.getElementById("logoStatTotal");
  const statsWith = document.getElementById("logoStatWithLogo");
  const statsUncached = document.getElementById("logoStatUncached");
  const statsMissing = document.getElementById("logoStatMissing");
  const progressContainer = document.getElementById("logosProgressContainer");
  const progressFill = document.getElementById("logosProgressFill");
  const statusText = document.getElementById("logosStatusText");
  const failedContainer = document.getElementById("logosCacheFailedContainer");
  const failedSummary = document.getElementById("logosCacheFailedSummary");
  const failedListEl = document.getElementById("logosCacheFailedList");
  const deleteAllFailedBtn = document.getElementById("deleteAllFailedLogoUrlsBtn");
  const resultsContainer = document.getElementById("logosResultsContainer");
  const resultsSummary = document.getElementById("logosResultsSummary");
  const matchesGrid = document.getElementById("logosMatchesGrid");

  if (!select) return;

  populateLogoSourceSelect(select);

  let lastLogoStats = null;
  let currentFailedLogoGroups = [];
  let isDeletingFailedLogos = false;

  const setFailedActionButtonsDisabled = (disabled) => {
    if (deleteAllFailedBtn) {
      deleteAllFailedBtn.disabled = disabled || currentFailedLogoGroups.length === 0;
    }
    if (failedListEl) {
      failedListEl
        .querySelectorAll(".btn-delete-failed-logo-url")
        .forEach((btn) => {
          btn.disabled = disabled;
        });
    }
  };

  const formatSourceName = formatLogoSourceName;

  const renderFailedLogoGroups = (groups) => {
    currentFailedLogoGroups = Array.isArray(groups) ? groups : [];
    if (!failedContainer || !failedListEl) return;

    if (currentFailedLogoGroups.length === 0) {
      failedContainer.classList.add("u-hidden");
      failedListEl.innerHTML = "";
      if (failedSummary) failedSummary.textContent = "";
      setFailedActionButtonsDisabled(true);
      return;
    }

    const showAllSources = select.value === "__ALL_SOURCES__";
    const totalAffected = countAffectedFailedChannels(currentFailedLogoGroups);
    if (failedSummary) {
      failedSummary.textContent = t("logos_cache_failed_summary", {
        urls: currentFailedLogoGroups.length,
        channels: totalAffected,
      });
    }

    failedListEl.innerHTML = "";
    const frag = document.createDocumentFragment();

    currentFailedLogoGroups.forEach((group) => {
      const row = document.createElement("div");
      row.className = "logos-failed-item";

      const channels = group.channels || [];
      const channelNames = channels.map((c) => c.name).filter(Boolean);
      const maxShown = 4;
      const shownNames = channelNames.slice(0, maxShown).join(", ");
      const moreCount = Math.max(0, channelNames.length - maxShown);
      const channelsText =
        moreCount > 0
          ? `${shownNames} (${t("logos_cache_failed_more_channels", { count: moreCount })})`
          : shownNames;
      const fullChannelsTitle = channelNames.join(", ");

      let sourceBadgesHtml = "";
      if (showAllSources) {
        const uniqueSources = Array.from(
          new Set(channels.map((c) => c.sourceId).filter(Boolean)),
        );
        sourceBadgesHtml = uniqueSources
          .map((sid) => {
            const sName = formatSourceName(sid);
            return `<span class="channel-order-source-badge" title="${escapeHtml(sName)}">${escapeHtml(sName)}</span>`;
          })
          .join("");
      }

      const reasonText =
        (group.reason && String(group.reason).trim()) ||
        t("logos_cache_failed_unknown_reason");

      row.innerHTML = `
        <div class="logos-failed-info">
          <div class="logos-failed-channels-line">
            <span class="logos-failed-channels" title="${escapeHtml(fullChannelsTitle)}">${escapeHtml(channelsText)}</span>
            ${sourceBadgesHtml}
          </div>
          <div class="logos-failed-url" title="${escapeHtml(group.url)}">${escapeHtml(group.url)}</div>
          <div class="logos-failed-reason" title="${escapeHtml(reasonText)}">
            ${iconHtml("alert-triangle", 13)}
            <span class="logos-failed-reason-label">${escapeHtml(t("logos_cache_failed_reason_label"))}</span>
            <span class="logos-failed-reason-text">${escapeHtml(reasonText)}</span>
          </div>
        </div>
        <div class="logos-failed-item-actions">
          <button type="button" class="btn btn-red btn-small btn-delete-failed-logo-url" title="${escapeHtml(t("btn_delete_failed_logo_url_title"))}">
            ${iconHtml("trash", 14)}
            <span>${escapeHtml(t("btn_delete_failed_logo_url"))}</span>
          </button>
        </div>
      `;

      const deleteBtn = row.querySelector(".btn-delete-failed-logo-url");
      if (deleteBtn) {
        deleteBtn.onclick = async () => {
          if (
            isAutoMatchRunning ||
            isLogoCachingRunning ||
            isDeletingFailedLogos
          ) {
            return;
          }
          const targetSource =
            select.value === "__ALL_SOURCES__" ? null : select.value;

          isDeletingFailedLogos = true;
          select.disabled = true;
          setFailedActionButtonsDisabled(true);
          try {
            await invoke("clear_specific_channel_logo_urls", {
              urls: [group.url],
              sourceId: targetSource,
            });
            currentFailedLogoGroups = currentFailedLogoGroups.filter(
              (g) => g.url !== group.url,
            );
            clearChannelLogoPreviewCache();
            invalidateChannelOrderCache(targetSource);
            invalidateEpgSourceCache(targetSource);
            renderFailedLogoGroups(currentFailedLogoGroups);
            await updateStats();
            if (state.currentSourceId) {
              await fetchEPG({ forceReload: true, skipScrollToNow: true });
            }
          } catch (err) {
            await showAlert(t("alert_error_title"), String(err));
          } finally {
            isDeletingFailedLogos = false;
            select.disabled = isAutoMatchRunning || isLogoCachingRunning;
            setFailedActionButtonsDisabled(
              isAutoMatchRunning || isLogoCachingRunning,
            );
            await updateStats();
          }
        };
      }

      frag.appendChild(row);
    });

    failedListEl.appendChild(frag);
    failedContainer.classList.remove("u-hidden");
    setFailedActionButtonsDisabled(
      isAutoMatchRunning || isLogoCachingRunning || isDeletingFailedLogos,
    );
  };

  const loadPersistedFailedLogos = async () => {
    if (isLogoCachingRunning || !failedContainer) return;
    const requestedVal = select.value;
    const targetSource =
      requestedVal === "__ALL_SOURCES__" ? null : requestedVal;
    try {
      const groups = await invoke("get_failed_logo_channels", {
        sourceId: targetSource,
      });
      if (select.value !== requestedVal || isLogoCachingRunning) return;
      renderFailedLogoGroups(groups || []);
    } catch (e) {
      console.error("Hiba a sikertelen logók lekérésekor:", e);
    }
  };

  if (deleteAllFailedBtn) {
    deleteAllFailedBtn.onclick = async () => {
      if (
        isAutoMatchRunning ||
        isLogoCachingRunning ||
        isDeletingFailedLogos ||
        currentFailedLogoGroups.length === 0
      ) {
        return;
      }

      const targetSource =
        select.value === "__ALL_SOURCES__" ? null : select.value;
      const urlsToDelete = currentFailedLogoGroups.map((g) => g.url);
      const affectedCount = countAffectedFailedChannels(currentFailedLogoGroups);

      const confirmed = await showConfirm(
        t("confirm_delete_all_failed_logo_urls_title"),
        t("confirm_delete_all_failed_logo_urls_msg", {
          urls: urlsToDelete.length,
          channels: affectedCount,
        }),
      );
      if (!confirmed) return;

      isDeletingFailedLogos = true;
      select.disabled = true;
      if (showMissingBtn) showMissingBtn.disabled = true;
      if (cacheLogosBtn) cacheLogosBtn.disabled = true;
      if (autoMatchBtn) autoMatchBtn.disabled = true;
      if (clearLogoUrlsBtn) clearLogoUrlsBtn.disabled = true;
      setFailedActionButtonsDisabled(true);

      try {
        const clearedCount = await invoke("clear_specific_channel_logo_urls", {
          urls: urlsToDelete,
          sourceId: targetSource,
        });
        clearChannelLogoPreviewCache();
        invalidateChannelOrderCache(targetSource);
        invalidateEpgSourceCache(targetSource);
        renderFailedLogoGroups([]);
        await updateStats();
        if (state.currentSourceId) {
          await fetchEPG({ forceReload: true, skipScrollToNow: true });
        }
        await showAlert(
          t("alert_success_title"),
          t("alert_failed_logo_urls_deleted", { count: clearedCount }),
        );
      } catch (err) {
        await showAlert(t("alert_error_title"), String(err));
      } finally {
        isDeletingFailedLogos = false;
        select.disabled = false;
        setFailedActionButtonsDisabled(false);
        await updateStats();
      }
    };
  }

  const updateStats = async () => {
    const targetSource =
      select.value === "__ALL_SOURCES__" ? null : select.value;
    try {
      const stats = await invoke("get_channel_logo_stats", {
        sourceId: targetSource,
      });
      lastLogoStats = stats;
      statsTotal.textContent = stats.totalChannels;
      statsWith.textContent = stats.withLogoCount;
      if (statsUncached) {
        statsUncached.textContent = stats.uncachedLogoCount ?? 0;
      }
      statsMissing.textContent = stats.missingLogoCount;
      if (!isAutoMatchRunning && !isLogoCachingRunning && !isDeletingFailedLogos) {
        const noMissing = stats.missingLogoCount === 0;
        const noUncached = (stats.uncachedLogoCount ?? 0) === 0;
        const hasAssignedUrls =
          Math.max(0, (stats.totalChannels || 0) - (stats.missingLogoCount || 0)) > 0;
        autoMatchBtn.disabled = noMissing;
        if (showMissingBtn) showMissingBtn.disabled = noMissing;
        if (cacheLogosBtn) cacheLogosBtn.disabled = noUncached;
        if (clearLogoUrlsBtn) clearLogoUrlsBtn.disabled = !hasAssignedUrls;
      }
    } catch (e) {
      console.error("Hiba a statisztika lekérésekor:", e);
    }
  };
  activeLogosTabUpdateStats = updateStats;

  select.onchange = () => {
    if (isAutoMatchRunning || isLogoCachingRunning || isDeletingFailedLogos) return;
    progressContainer.classList.add("u-hidden");
    resultsContainer.classList.add("u-hidden");
    updateStats();
    loadPersistedFailedLogos();
  };

  const setCacheLogosRunningState = (running) => {
    isLogoCachingRunning = running;
    setFailedActionButtonsDisabled(running || isDeletingFailedLogos);
    if (!cacheLogosBtn) return;
    if (running) {
      cacheLogosBtn.className = "btn btn-red";
      cacheLogosBtn.disabled = false;
      cacheLogosBtn.innerHTML = `<span data-icon="stop" data-icon-size="15">${iconHtml("stop", 15)}</span><span data-i18n="btn_stop_cache_logos">${escapeHtml(t("btn_stop_cache_logos"))}</span>`;
      select.disabled = true;
      autoMatchBtn.disabled = true;
      if (showMissingBtn) showMissingBtn.disabled = true;
      if (clearLogoUrlsBtn) clearLogoUrlsBtn.disabled = true;
    } else {
      cacheLogosBtn.className = "btn btn-blue";
      cacheLogosBtn.innerHTML = `<span data-icon="download" data-icon-size="15">${iconHtml("download", 15)}</span><span data-i18n="btn_cache_source_logos">${escapeHtml(t("btn_cache_source_logos"))}</span>`;
      select.disabled = false;
    }
  };

  if (cacheLogosBtn) {
    cacheLogosBtn.onclick = async () => {
      if (isLogoCachingRunning) {
        isLogoCachingRunning = false;
        statusText.textContent = t("logos_stopping");
        cacheLogosBtn.disabled = true;
        return;
      }

      const targetSource =
        select.value === "__ALL_SOURCES__" ? null : select.value;

      // Stop any background restore-logo caching so it cannot race with manual caching
      restoreLogoCacheSeq++;

      let uncachedList = [];
      try {
        uncachedList = await invoke("get_uncached_logo_channels", {
          sourceId: targetSource,
          includeFailed: true,
        });
      } catch (err) {
        await showAlert(
          t("alert_error_title"),
          `${t("channels_load_error")} ${err}`,
        );
        return;
      }

      if (!uncachedList || uncachedList.length === 0) {
        await showAlert(
          t("alert_info_title") || "Info",
          t("logos_no_uncached"),
        );
        renderFailedLogoGroups([]);
        await updateStats();
        return;
      }

      setCacheLogosRunningState(true);
      renderFailedLogoGroups([]);
      if (isAndroid()) {
        setSyncWakeLock(true).catch(() => {});
      }

      let cachedCount = 0;
      let failedCount = 0;
      let doneCount = 0;
      let wasStopped = false;
      const totalCount = uncachedList.length;
      const runFailedGroups = [];

      // Deduplicate downloads by URL while keeping exact per-channel counts
      const urlGroups = [];
      const urlGroupMap = new Map();
      for (const item of uncachedList) {
        const cleanUrl = (item?.logoUrl || "").trim();
        if (!cleanUrl) continue;
        let group = urlGroupMap.get(cleanUrl);
        if (!group) {
          group = { url: cleanUrl, items: [] };
          urlGroupMap.set(cleanUrl, group);
          urlGroups.push(group);
        }
        group.items.push(item);
      }

      try {
        progressContainer.classList.remove("u-hidden");
        resultsContainer.classList.add("u-hidden");
        progressFill.style.width = "0%";
        statusText.textContent = t("logos_caching_progress", {
          current: 0,
          total: totalCount,
          channel: uncachedList[0]?.name || "",
          done: 0,
          cached: 0,
          failed: 0,
        });

        let lastStatsRefreshMs = 0;
        wasStopped = await runHostAwareLogoQueue(
          urlGroups,
          () => isLogoCachingRunning,
          async (group) => {
            const groupLen = group.items.length;
            try {
              const uri = await invoke("cache_logo", {
                url: group.url,
                forceRetry: true,
              });
              if (uri) {
                resolvedChannelLogoCache.set(group.url, uri);
                cachedCount += groupLen;
              } else {
                failedCount += groupLen;
                runFailedGroups.push({
                  url: group.url,
                  reason: t("logos_cache_failed_unknown_reason"),
                  channels: group.items.map((it) => ({
                    id: it.id,
                    sourceId: it.sourceId,
                    name: it.name,
                  })),
                });
              }
            } catch (err) {
              failedCount += groupLen;
              const reason =
                err instanceof Error
                  ? err.message
                  : String(err || t("logos_cache_failed_unknown_reason"));
              runFailedGroups.push({
                url: group.url,
                reason,
                channels: group.items.map((it) => ({
                  id: it.id,
                  sourceId: it.sourceId,
                  name: it.name,
                })),
              });
            } finally {
              doneCount += groupLen;
              const lastChannelName =
                group.items[groupLen - 1]?.name || "";
              const pct = Math.round((doneCount / totalCount) * 100);
              progressFill.style.width = `${pct}%`;
              statusText.textContent = t("logos_caching_progress", {
                current: doneCount,
                total: totalCount,
                channel: lastChannelName,
                done: doneCount,
                cached: cachedCount,
                failed: failedCount,
              });
              const nowMs = Date.now();
              if (nowMs - lastStatsRefreshMs >= 350 || doneCount >= totalCount) {
                lastStatsRefreshMs = nowMs;
                updateStats().catch(() => {});
              }
            }
          },
          4,
        );

        progressFill.style.width = "100%";
        statusText.textContent = wasStopped
          ? t("logos_cache_stopped", {
              count: cachedCount,
              cached: cachedCount,
              failed: failedCount,
            })
          : t("logos_cache_summary", {
              total: totalCount,
              cached: cachedCount,
              failed: failedCount,
            });

        renderFailedLogoGroups(runFailedGroups);

        invalidateEpgSourceCache(targetSource);
        invalidateChannelOrderCache(targetSource);
        clearChannelLogoPreviewCache();

        if (state.currentSourceId) {
          await fetchEPG({ forceReload: true, skipScrollToNow: true });
        }
        await updateStats();
      } finally {
        setCacheLogosRunningState(false);
        await updateStats();
        if (isAndroid()) {
          setSyncWakeLock(false).catch(() => {});
        }
      }
    };
  }

  if (clearLogoUrlsBtn) {
    clearLogoUrlsBtn.onclick = async () => {
      if (isAutoMatchRunning || isLogoCachingRunning) return;

      const targetSource =
        select.value === "__ALL_SOURCES__" ? null : select.value;

      let stats = lastLogoStats;
      try {
        stats = await invoke("get_channel_logo_stats", {
          sourceId: targetSource,
        });
        lastLogoStats = stats;
      } catch (err) {
        await showAlert(
          t("alert_error_title"),
          `${t("channels_load_error")} ${err}`,
        );
        return;
      }

      const assignedCount = Math.max(
        0,
        (stats?.totalChannels || 0) - (stats?.missingLogoCount || 0),
      );
      if (assignedCount === 0) {
        await showAlert(
          t("alert_info_title") || "Info",
          t("alert_logo_urls_none"),
        );
        await updateStats();
        return;
      }

      let confirmMsg;
      if (targetSource) {
        const srcObj = state.sources.find((s) => s.id === targetSource);
        const sourceName =
          srcObj?.name ||
          select.options[select.selectedIndex]?.textContent ||
          targetSource;
        confirmMsg = t("confirm_clear_logo_urls_source", {
          source: sourceName,
          count: assignedCount,
        });
      } else {
        confirmMsg = t("confirm_clear_logo_urls_all", {
          count: assignedCount,
        });
      }

      const confirmed = await showConfirm(
        t("confirm_clear_logo_urls_title"),
        confirmMsg,
      );
      if (!confirmed) return;

      select.disabled = true;
      clearLogoUrlsBtn.disabled = true;
      if (showMissingBtn) showMissingBtn.disabled = true;
      if (cacheLogosBtn) cacheLogosBtn.disabled = true;
      if (autoMatchBtn) autoMatchBtn.disabled = true;

      try {
        const clearedCount = await invoke("clear_channel_logo_urls", {
          sourceId: targetSource,
        });
        clearChannelLogoPreviewCache();
        invalidateChannelOrderCache(targetSource);
        invalidateEpgSourceCache(targetSource);
        progressContainer.classList.add("u-hidden");
        resultsContainer.classList.add("u-hidden");
        renderFailedLogoGroups([]);
        await updateStats();
        if (state.currentSourceId) {
          await fetchEPG({ forceReload: true, skipScrollToNow: true });
        }
        await showAlert(
          t("alert_success_title"),
          t("alert_logo_urls_cleared", { count: clearedCount }),
        );
      } catch (err) {
        await showAlert(t("alert_error_title"), String(err));
      } finally {
        select.disabled = false;
        await updateStats();
      }
    };
  }

  if (showMissingBtn) {
    showMissingBtn.onclick = () => {
      if (isAutoMatchRunning) return;
      const targetSource =
        select.value === "__ALL_SOURCES__" ? null : select.value;
      openMissingLogosModal(targetSource, updateStats);
    };
  }

  const setButtonRunningState = (running) => {
    isAutoMatchRunning = running;
    setFailedActionButtonsDisabled(running || isDeletingFailedLogos);
    if (running) {
      autoMatchBtn.className = "btn btn-red";
      autoMatchBtn.innerHTML = `<span data-icon="player-stop" data-icon-size="15">${iconHtml("player-stop", 15)}</span><span>${escapeHtml(t("btn_stop_auto_match") || "Leállítás")}</span>`;
      autoMatchBtn.disabled = false;
      select.disabled = true;
      if (showMissingBtn) showMissingBtn.disabled = true;
      if (cacheLogosBtn) cacheLogosBtn.disabled = true;
      if (clearLogoUrlsBtn) clearLogoUrlsBtn.disabled = true;
    } else {
      autoMatchBtn.className = "btn btn-green";
      autoMatchBtn.innerHTML = `<span data-icon="bolt" data-icon-size="15">${iconHtml("bolt", 15)}</span><span data-i18n="btn_auto_match_logos">${escapeHtml(t("btn_auto_match_logos") || "Hiányzó logók automatikus keresése")}</span>`;
      select.disabled = false;
      if (cacheLogosBtn) cacheLogosBtn.disabled = false;
    }
  };

  autoMatchBtn.onclick = async () => {
    if (isAutoMatchRunning) {
      isAutoMatchRunning = false;
      statusText.textContent = t("logos_stopping");
      autoMatchBtn.disabled = true;
      return;
    }

    const targetSource =
      select.value === "__ALL_SOURCES__" ? null : select.value;

    // Stop any background restore-logo caching so it cannot race with auto-match
    restoreLogoCacheSeq++;

    let missingChannels = [];
    try {
      missingChannels = await invoke("get_missing_logo_channels", {
        sourceId: targetSource,
      });
    } catch (err) {
      await showAlert(
        t("alert_error_title"),
        `${t("channels_load_error")} ${err}`,
      );
      return;
    }

    if (!missingChannels || missingChannels.length === 0) {
      await showAlert(t("alert_info_title") || "Info", t("logos_no_missing"));
      return;
    }

    await updateStats();
    setButtonRunningState(true);
    if (isAndroid()) {
      setSyncWakeLock(true).catch(() => {});
    }
    try {
    progressContainer.classList.remove("u-hidden");
    progressFill.style.width = "0%";
    statusText.textContent =
      t("logos_preloading") ||
      "Adatforrások gyorstárazása (tv-logo, iptv-org)...";

    // Rejtjük el az előnézeti rácsot a keresés idejére
    resultsContainer.classList.add("u-hidden");
    resultsSummary.textContent = "";
    matchesGrid.innerHTML = "";

    // Aktuális számláló értékek beolvasása a valós idejű léptetéshez
    let currentWithLogo = parseInt(statsWith.textContent, 10) || 0;
    let currentUncached =
      (statsUncached ? parseInt(statsUncached.textContent, 10) : NaN) || 0;
    let currentMissing =
      parseInt(statsMissing.textContent, 10) || missingChannels.length;

    // 1. LÉPÉS: Források fájllistájának / fanézetének előzetes gyorstárazása a kereséshez
    try {
      await invoke("preload_logo_sources");
    } catch (preloadErr) {
      console.warn(
        "Figyelmeztetés az adatforrások gyorstárazásakor:",
        preloadErr,
      );
    }

    const makeChannelKey = (sourceId, channelId) => `${sourceId}::${channelId}`;
    const channelByKey = new Map();
    for (const ch of missingChannels) {
      channelByKey.set(makeChannelKey(ch.sourceId, ch.id), ch);
    }
    const matchedByKey = new Map();
    const excludedUrlsByKey = new Map();
    const addExcludedUrl = (key, url) => {
      const clean = (url || "").trim();
      if (!clean) return;
      let set = excludedUrlsByKey.get(key);
      if (!set) {
        set = new Set();
        excludedUrlsByKey.set(key, set);
      }
      set.add(clean);
    };

    let round2Channels = [];
    let failedCount = 0;
    let wasStopped = false;

    const includeWikiCheck = document.getElementById(
      "logoIncludeWikimediaCheck",
    );
    const includeWiki = includeWikiCheck ? includeWikiCheck.checked : true;

    // 2. LÉPÉS: 1. KÖR - Keresés a gyorstárazott GitHub forrásokban (tv-logo és iptv-org) kötegelve
    const BATCH_SIZE = 30;
    for (let start = 0; start < missingChannels.length; start += BATCH_SIZE) {
      if (!isAutoMatchRunning) {
        wasStopped = true;
        break;
      }

      const slice = missingChannels.slice(start, start + BATCH_SIZE);
      const percent = Math.round((start / missingChannels.length) * 100);
      progressFill.style.width = percent + "%";
      const lastCh = slice[slice.length - 1];
      statusText.textContent = t("logos_round1_msg", {
        current: start + slice.length,
        total: missingChannels.length,
        channel: lastCh ? lastCh.name : "",
      });

      try {
        const matches = await invoke("find_channel_logos_github_batch", {
          items: slice.map((ch) => ({
            sourceId: ch.sourceId,
            channelId: ch.id,
            channelName: ch.name,
            customName: ch.customName || null,
            countryCode: ch.countryCode,
            excludedUrls: [],
          })),
        });

        let lastMatched = null;
        for (let idx = 0; idx < slice.length; idx++) {
          const ch = slice[idx];
          const match = Array.isArray(matches) ? matches[idx] : null;
          if (match) {
            matchedByKey.set(makeChannelKey(match.sourceId, match.channelId), match);
            currentMissing = Math.max(0, currentMissing - 1);
            if (match.cachedData) {
              currentWithLogo++;
            } else {
              currentUncached++;
            }
            lastMatched = { ch, match };
          } else {
            round2Channels.push(ch);
          }
        }
        statsWith.textContent = currentWithLogo;
        if (statsUncached) {
          statsUncached.textContent = currentUncached;
        }
        statsMissing.textContent = currentMissing;

        if (lastMatched) {
          statusText.textContent = t("logos_found_channel", {
            current: start + slice.length,
            total: missingChannels.length,
            channel: lastMatched.ch.name,
            source: lastMatched.match.sourceName,
          });
        }
      } catch (err) {
        console.error("Hiba a csatornák kötegelt keresésekor (GitHub):", err);
        round2Channels.push(...slice);
      }
    }

    await updateStats();
    currentWithLogo = parseInt(statsWith.textContent, 10) || currentWithLogo;
    currentUncached =
      (statsUncached ? parseInt(statsUncached.textContent, 10) : NaN) ||
      currentUncached;
    currentMissing = parseInt(statsMissing.textContent, 10) || 0;

    // 2.b LÉPÉS: 2. KÖR - Online keresés a Wikimédián a GitHubon nem talált logókhoz
    if (round2Channels.length > 0 && includeWiki && isAutoMatchRunning) {
      statusText.textContent = (
        t("logos_round2_start") ||
        "2. Kör: Online keresés a Wikimédián a maradék {count} csatornához..."
      ).replace("{count}", round2Channels.length);
      progressFill.style.width = "0%";

      for (let k = 0; k < round2Channels.length; k++) {
        if (!isAutoMatchRunning) {
          wasStopped = true;
          break;
        }

        const ch = round2Channels[k];
        const percent2 = Math.round((k / round2Channels.length) * 100);
        progressFill.style.width = percent2 + "%";

        const searchMsg2 = (
          t("logos_round2_msg") ||
          "2. Kör (Wikimedia): [{current}/{total}] {channel} keresése..."
        )
          .replace("{current}", k + 1)
          .replace("{total}", round2Channels.length)
          .replace("{channel}", ch.name);
        statusText.textContent = searchMsg2;

        try {
          const match = await invoke("find_channel_logo_wikimedia", {
            sourceId: ch.sourceId,
            channelId: ch.id,
            channelName: ch.name,
            customName: ch.customName || null,
            countryCode: ch.countryCode,
          });

          if (match) {
            matchedByKey.set(makeChannelKey(match.sourceId, match.channelId), match);

            currentMissing = Math.max(0, currentMissing - 1);
            if (match.cachedData) {
              currentWithLogo++;
              statsWith.textContent = currentWithLogo;
            } else {
              currentUncached++;
              if (statsUncached) {
                statsUncached.textContent = currentUncached;
              }
            }
            statsMissing.textContent = currentMissing;

            const foundMsg = (
              t("logos_found_channel") ||
              "[{current}/{total}] {channel} → Találat ({source})"
            )
              .replace("{current}", k + 1)
              .replace("{total}", round2Channels.length)
              .replace("{channel}", ch.name)
              .replace("{source}", match.sourceName);
            statusText.textContent = foundMsg;
          } else {
            failedCount++;
          }
        } catch (err) {
          console.error(
            "Hiba a csatorna keresésekor (Wikimedia):",
            ch.name,
            err,
          );
          failedCount++;
        }
      }
    } else if (round2Channels.length > 0) {
      failedCount += round2Channels.length;
    }

    // 3. LÉPÉS: Amint végzett a kereséssel, letölti és gyorstárazza az újonnan talált, még nem cache-elt logókat.
    // Ha egy külső URL letöltése meghiúsul (pl. 404/HTML), törli a hibás URL-t, kizárólistára teszi,
    // és célzott fallback körben megpróbál működő alternatívát találni a következő forrásokból.
    const downloadMatchItems = async (items) => {
      if (!items || items.length === 0 || !isAutoMatchRunning) {
        return { stopped: false, failedItems: [] };
      }

      statusText.textContent = (
        t("logos_search_phase_done") ||
        "Keresés kész. {count} logó letöltése folyamatban..."
      ).replace("{count}", items.length);
      progressFill.style.width = "0%";

      // URL alapú deduplikáció: azonos logót egyszer töltünk le, minden érintett csatornán frissítjük
      const dlGroups = [];
      const dlGroupMap = new Map();
      for (const item of items) {
        const cleanUrl = (item.logoUrl || "").trim();
        if (!cleanUrl) continue;
        let grp = dlGroupMap.get(cleanUrl);
        if (!grp) {
          grp = { url: cleanUrl, items: [] };
          dlGroupMap.set(cleanUrl, grp);
          dlGroups.push(grp);
        }
        grp.items.push(item);
      }

      let completedDownloads = 0;
      let lastDlStatsMs = 0;
      const failedItems = [];
      const dlStopped = await runHostAwareLogoQueue(
        dlGroups,
        () => isAutoMatchRunning,
        async (grp) => {
          try {
            const dataUri = await invoke("cache_logo", {
              url: grp.url,
              forceRetry: true,
            });
            if (dataUri) {
              resolvedChannelLogoCache.set(grp.url, dataUri);
              for (const item of grp.items) {
                item.cachedData = dataUri;
              }
            } else {
              for (const item of grp.items) {
                item.cachedData = null;
                addExcludedUrl(makeChannelKey(item.sourceId, item.channelId), grp.url);
                failedItems.push(item);
              }
            }
          } catch (dlErr) {
            console.warn("Hiba a logó letöltésekor:", grp.url, dlErr);
            for (const item of grp.items) {
              item.cachedData = null;
              addExcludedUrl(makeChannelKey(item.sourceId, item.channelId), grp.url);
              failedItems.push(item);
            }
          } finally {
            completedDownloads += grp.items.length;
            const dlPercent = Math.round(
              (completedDownloads / items.length) * 100,
            );
            progressFill.style.width = dlPercent + "%";
            const lastItem = grp.items[grp.items.length - 1];
            const dlMsg = (
              t("logos_downloading_progress") ||
              "Logók letöltése: [{current}/{total}] {channel}..."
            )
              .replace("{current}", completedDownloads)
              .replace("{total}", items.length)
              .replace("{channel}", lastItem?.channelName || "");
            statusText.textContent = dlMsg;
            const nowMs = Date.now();
            if (
              nowMs - lastDlStatsMs >= 350 ||
              completedDownloads >= items.length
            ) {
              lastDlStatsMs = nowMs;
              updateStats().catch(() => {});
            }
          }
        },
        4,
      );

      await updateStats();
      return { stopped: dlStopped, failedItems };
    };

    const itemsToDownload = Array.from(matchedByKey.values()).filter(
      (m) => !m.cachedData,
    );
    await updateStats();
    let pendingFailed = [];
    if (itemsToDownload.length > 0 && isAutoMatchRunning) {
      const dlRes = await downloadMatchItems(itemsToDownload);
      if (dlRes.stopped) {
        wasStopped = true;
      }
      pendingFailed = dlRes.failedItems;
    }

    // 3.b LÉPÉS: Célzott fallback kör a letöltési hibára futott URL-ekhez (max. 2 pótpróba)
    const MAX_FALLBACK_ROUNDS = 2;
    let fallbackRound = 0;
    while (
      pendingFailed.length > 0 &&
      fallbackRound < MAX_FALLBACK_ROUNDS &&
      isAutoMatchRunning
    ) {
      fallbackRound++;
      const uniqueFailedMap = new Map();
      for (const m of pendingFailed) {
        uniqueFailedMap.set(makeChannelKey(m.sourceId, m.channelId), m);
      }
      const uniqueFailed = Array.from(uniqueFailedMap.values());
      const nextToDownload = [];

      progressFill.style.width = "0%";
      for (let f = 0; f < uniqueFailed.length; f++) {
        if (!isAutoMatchRunning) {
          wasStopped = true;
          break;
        }
        const deadMatch = uniqueFailed[f];
        const key = makeChannelKey(deadMatch.sourceId, deadMatch.channelId);
        const ch = channelByKey.get(key);

        // Töröljük a hibás, letölthetetlen URL-t a csatornáról és a találatok közül
        matchedByKey.delete(key);
        try {
          await invoke("set_channel_logo", {
            sourceId: deadMatch.sourceId,
            channelId: deadMatch.channelId,
            logoUrl: "",
          });
        } catch (_) {}

        if (!ch) {
          failedCount++;
          continue;
        }

        const fbPct = Math.round((f / uniqueFailed.length) * 100);
        progressFill.style.width = fbPct + "%";
        statusText.textContent = (
          t("logos_fallback_progress") ||
          "Alternatív forrás keresése hibás URL helyett: [{current}/{total}] {channel}..."
        )
          .replace("{current}", f + 1)
          .replace("{total}", uniqueFailed.length)
          .replace("{channel}", ch.name);

        const excludedUrls = Array.from(excludedUrlsByKey.get(key) || []);
        let altMatch = null;
        try {
          altMatch = await invoke("find_channel_logo_github", {
            sourceId: ch.sourceId,
            channelId: ch.id,
            channelName: ch.name,
            customName: ch.customName || null,
            countryCode: ch.countryCode,
            excludedUrls,
          });
        } catch (err) {
          console.warn("Fallback GitHub keresési hiba:", ch.name, err);
        }

        if (!altMatch && includeWiki && isAutoMatchRunning) {
          try {
            altMatch = await invoke("find_channel_logo_wikimedia", {
              sourceId: ch.sourceId,
              channelId: ch.id,
              channelName: ch.name,
              customName: ch.customName || null,
              countryCode: ch.countryCode,
              excludedUrls,
            });
          } catch (err) {
            console.warn("Fallback Wikimedia keresési hiba:", ch.name, err);
          }
        }

        if (altMatch) {
          matchedByKey.set(key, altMatch);
          if (!altMatch.cachedData) {
            nextToDownload.push(altMatch);
          }
        } else {
          failedCount++;
        }
      }

      if (nextToDownload.length > 0 && isAutoMatchRunning) {
        const dlRes = await downloadMatchItems(nextToDownload);
        if (dlRes.stopped) {
          wasStopped = true;
        }
        pendingFailed = dlRes.failedItems;
      } else {
        pendingFailed = [];
      }
    }

    // Ha az utolsó fallback kör után is maradt letölthetetlen URL, ne hagyjunk törött linket a csatornán
    if (pendingFailed.length > 0) {
      const cleanedKeys = new Set();
      for (const deadMatch of pendingFailed) {
        const key = makeChannelKey(deadMatch.sourceId, deadMatch.channelId);
        if (cleanedKeys.has(key)) continue;
        cleanedKeys.add(key);
        matchedByKey.delete(key);
        failedCount++;
        try {
          await invoke("set_channel_logo", {
            sourceId: deadMatch.sourceId,
            channelId: deadMatch.channelId,
            logoUrl: "",
          });
        } catch (_) {}
      }
      await updateStats();
    }

    const matchedList = Array.from(matchedByKey.values());

    // 4. LÉPÉS: Csak a teljes folyamat befejezése után listázza ki a megtalált logókat
    resultsContainer.classList.remove("u-hidden");
    matchesGrid.innerHTML = "";

    matchedList.forEach((m) => {
      matchesGrid.appendChild(buildMatchedLogoPreviewCard(m));
    });

    // Frissítjük a memóriában lévő EPG adatokat és újrarajzoljuk az EPG-t
    if (matchedList.length > 0) {
      invalidateChannelOrderCache(targetSource);
      invalidateEpgSourceCache(targetSource);
      syncMatchedLogosIntoLiveEpg(matchedList);
    }

    progressFill.style.width = "100%";
    if (wasStopped) {
      statusText.textContent = (
        t("logos_status_stopped") ||
        "Keresés megállítva. Megtalált logók: {count} db."
      ).replace("{count}", matchedList.length);
    } else {
      statusText.textContent = t("status_ready") || "Kész!";
    }

    setButtonRunningState(false);

    resultsSummary.textContent = (
      t("logos_search_summary") ||
      "Vizsgált hiányzó csatornák: {missing}. Sikeresen megtalálva: {matched}, sikertelen: {failed}."
    )
      .replace(
        "{missing}",
        wasStopped ? matchedList.length + failedCount : missingChannels.length,
      )
      .replace("{matched}", matchedList.length)
      .replace("{failed}", failedCount);

    if (matchedList.length === 0 && !wasStopped) {
      matchesGrid.innerHTML = `<p class="empty-list-message empty-list-message--grid">${t("logo_search_no_results")}</p>`;
    }

    await updateStats();
    await loadPersistedFailedLogos();
    } finally {
      setButtonRunningState(false);
      await updateStats();
      if (isAndroid()) {
        setSyncWakeLock(false).catch(() => {});
      }
    }
  };

  setupLogoDeduplicationHandlers();
  await updateStats();
  await loadPersistedFailedLogos();
}

let isLogoDedupSetup = false;
function setupLogoDeduplicationHandlers() {
  const findBtn = document.getElementById("findDuplicateLogosBtn");
  const dedupBtn = document.getElementById("deduplicateLogosBtn");
  const resultsEl = document.getElementById("logoDedupResults");
  const summaryEl = document.getElementById("logoDedupSummary");
  const listEl = document.getElementById("logoDedupList");

  if (!findBtn || !dedupBtn || isLogoDedupSetup) return;
  isLogoDedupSetup = true;

  findBtn.onclick = async () => {
    findBtn.disabled = true;
    dedupBtn.classList.add("u-hidden");
    resultsEl.classList.add("u-hidden");
    setExportImportStatus(
      "logoDedupStatus",
      t("logo_dedup_searching"),
      "loading",
    );

    try {
      const report = await invoke("find_duplicate_logos");
      if (!report.duplicateGroups || report.duplicateGroups.length === 0) {
        setExportImportStatus(
          "logoDedupStatus",
          t("logo_dedup_no_duplicates"),
          "success",
        );
        summaryEl.textContent = t("logo_dedup_no_duplicates");
        listEl.innerHTML = "";
        resultsEl.classList.remove("u-hidden");
      } else {
        const foundMsg = t("logo_dedup_found")
          .replace("{count}", report.redundantCount)
          .replace("{groups}", report.duplicateGroups.length)
          .replace("{size}", formatByteSize(report.potentialSavedBytes));

        setExportImportStatus("logoDedupStatus", foundMsg, "success");
        summaryEl.textContent = foundMsg;
        dedupBtn.classList.remove("u-hidden");

        listEl.innerHTML = "";
        report.duplicateGroups.forEach((g) => {
          const groupDiv = document.createElement("div");
          groupDiv.className = "logo-dedup-group";

          const channelsLabel =
            g.channels && g.channels.length > 0 ? g.channels.join(", ") : "N/A";

          groupDiv.innerHTML = `
            <div class="logo-dedup-thumb"></div>
            <div class="logo-dedup-details">
              <div class="logo-dedup-channels">
                ${escapeHtml(channelsLabel)}
                <span class="logo-dedup-badge">${g.urls.length} URLs</span>
                <span class="logo-dedup-badge">${escapeHtml(formatByteSize(g.byteSize))}</span>
              </div>
              <div class="logo-dedup-urls">
                ${g.urls.map((u) => `<span>${iconHtml("link", 13)} ${escapeHtml(u)}</span>`).join("")}
              </div>
            </div>
          `;
          appendSafeImage(
            groupDiv.querySelector(".logo-dedup-thumb"),
            g.sampleData,
            { onErrorMode: "errText" },
          );
          listEl.appendChild(groupDiv);
        });
        resultsEl.classList.remove("u-hidden");
      }
    } catch (err) {
      console.error(err);
      setExportImportStatus(
        "logoDedupStatus",
        t("logo_dedup_error") + err,
        "error",
      );
    } finally {
      findBtn.disabled = false;
    }
  };

  dedupBtn.onclick = async () => {
    const confirmed = await showConfirm(
      t("btn_deduplicate_logos"),
      t("logo_dedup_confirm"),
    );
    if (!confirmed) return;

    dedupBtn.disabled = true;
    findBtn.disabled = true;
    setExportImportStatus(
      "logoDedupStatus",
      t("logo_dedup_optimizing"),
      "loading",
    );

    try {
      const res = await invoke("deduplicate_logos");
      const successMsg = t("logo_dedup_success")
        .replace("{removedUrls}", res.removedUrls)
        .replace("{removedImages}", res.removedImages)
        .replace("{freedSize}", formatByteSize(res.freedBytes));

      setExportImportStatus("logoDedupStatus", successMsg, "success");
      await showAlert(t("alert_success_title"), successMsg);
      resultsEl.classList.add("u-hidden");
      dedupBtn.classList.add("u-hidden");

      clearChannelLogoPreviewCache();
      invalidateChannelOrderCache();
      invalidateEpgSourceCache();
      await fetchEPG({ forceReload: true });
    } catch (err) {
      console.error(err);
      setExportImportStatus(
        "logoDedupStatus",
        t("logo_dedup_error") + err,
        "error",
      );
      await showAlert(t("alert_error_title"), err);
    } finally {
      findBtn.disabled = false;
      dedupBtn.disabled = false;
    }
  };
}

let currentSettingsPresets = [];
let currentChannelOrderList = [];
const resolvedChannelLogoCache = new Map();

export function clearChannelLogoPreviewCache() {
  resolvedChannelLogoCache.clear();
}

function getTvPlaceholderHtml() {
  const tvPlaceholderSvg = Icons ? Icons.get("device-tv", { size: 18 }) : "TV";
  return `<span class="logo-preview-placeholder">${tvPlaceholderSvg}</span>`;
}

function setLogoPreviewImg(previewEl, src, onFail) {
  if (!previewEl) return;
  previewEl.innerHTML = "";
  const img = appendSafeImage(previewEl, src);
  if (!img) {
    if (onFail) onFail();
    else previewEl.innerHTML = getTvPlaceholderHtml();
    return;
  }
  img.onerror = () => {
    img.onerror = null;
    if (onFail) onFail();
    else previewEl.innerHTML = getTvPlaceholderHtml();
  };
}

function syncCachedLogoToEpgState(ch, dataUri) {
  if (!ch || !dataUri) return;
  ch.cachedIcon = dataUri;
  if (state.epgData && state.epgData.channels) {
    const liveCh = state.epgData.channels.find((c) => c.id === ch.id);
    if (liveCh) liveCh.cachedIcon = dataUri;
  }
  if (state.epgData && state.epgData.rawChannels) {
    const rawCh = state.epgData.rawChannels.find((c) => c.id === ch.id);
    if (rawCh) rawCh.cachedIcon = dataUri;
  }
}

const pendingChannelLogoPromises = new Map();
const logoCacheQueue = [];
let activeLogoCacheJobs = 0;
const MAX_CONCURRENT_LOGO_CACHE = 4;

function pumpLogoCacheQueue() {
  while (activeLogoCacheJobs < MAX_CONCURRENT_LOGO_CACHE && logoCacheQueue.length > 0) {
    const job = logoCacheQueue.shift();
    activeLogoCacheJobs++;
    invoke("cache_logo", { url: job.url, forceRetry: !!job.forceRetry })
      .then((res) => job.resolve(res || null))
      .catch(() => job.resolve(null))
      .finally(() => {
        activeLogoCacheJobs--;
        pumpLogoCacheQueue();
      });
  }
}

function enqueueLogoCacheRequest(url, options = {}) {
  const forceRetry = !!options.forceRetry;
  const bypassMemoryCache = !!options.bypassMemoryCache;
  if (!bypassMemoryCache && resolvedChannelLogoCache.has(url)) {
    return Promise.resolve(resolvedChannelLogoCache.get(url));
  }
  if (!forceRetry && pendingChannelLogoPromises.has(url)) {
    return pendingChannelLogoPromises.get(url);
  }
  const p = new Promise((resolve) => {
    logoCacheQueue.push({ url, forceRetry, resolve });
    pumpLogoCacheQueue();
  })
    .then((dataUri) => {
      if (dataUri) {
        resolvedChannelLogoCache.set(url, dataUri);
      }
      return dataUri;
    })
    .finally(() => {
      if (pendingChannelLogoPromises.get(url) === p) {
        pendingChannelLogoPromises.delete(url);
      }
    });
  pendingChannelLogoPromises.set(url, p);
  return p;
}

export function ensureChannelLogoCached(ch, onResolved, options = {}) {
  if (!ch) return;
  const rawUrl = (ch.customIcon || ch.icon || "").trim();
  if (!rawUrl) return;
  if (!options.forceRetry && (ch.cachedIcon || ch.iconFailed)) return;
  if (!rawUrl.startsWith("http://") && !rawUrl.startsWith("https://")) return;

  if (!options.forceRetry && resolvedChannelLogoCache.has(rawUrl)) {
    const cached = resolvedChannelLogoCache.get(rawUrl);
    ch.iconFailed = false;
    syncCachedLogoToEpgState(ch, cached);
    if (typeof onResolved === "function") onResolved(cached);
    return;
  }

  enqueueLogoCacheRequest(rawUrl, {
    forceRetry: !!options.forceRetry,
    bypassMemoryCache: !!options.forceRetry,
  }).then((dataUri) => {
    const currentUrl = (ch.customIcon || ch.icon || "").trim();
    if (currentUrl !== rawUrl) return;
    if (dataUri) {
      ch.iconFailed = false;
      syncCachedLogoToEpgState(ch, dataUri);
      if (typeof onResolved === "function") onResolved(dataUri);
    } else {
      ch.iconFailed = true;
    }
  });
}

let restoreLogoCacheSeq = 0;

export async function ensureRestoredLogosCached() {
  const seq = ++restoreLogoCacheSeq;
  let wakeLockAcquired = false;
  try {
    const rawUrls = await invoke("get_restored_uncached_logo_urls");
    if (
      seq !== restoreLogoCacheSeq ||
      isLogoCachingRunning ||
      isAutoMatchRunning ||
      !Array.isArray(rawUrls) ||
      rawUrls.length === 0
    ) {
      return;
    }

    const uniqueUrls = Array.from(
      new Set(
        rawUrls
          .map((u) => (typeof u === "string" ? u.trim() : ""))
          .filter((u) => u.startsWith("http://") || u.startsWith("https://")),
      ),
    );
    if (uniqueUrls.length === 0) return;

    if (isAndroid()) {
      await setSyncWakeLock(true).catch(() => {});
      wakeLockAcquired = true;
    }

    let cachedAny = false;
    const BATCH_SIZE = 4;
    let batchesDone = 0;
    for (let i = 0; i < uniqueUrls.length; i += BATCH_SIZE) {
      if (seq !== restoreLogoCacheSeq || isLogoCachingRunning || isAutoMatchRunning) {
        return;
      }
      const batch = uniqueUrls.slice(i, i + BATCH_SIZE);
      const results = await Promise.all(
        batch.map((url) => enqueueLogoCacheRequest(url, { forceRetry: true })),
      );
      if (results.some(Boolean)) {
        cachedAny = true;
      }
      batchesDone++;
      if (batchesDone % 3 === 0) {
        refreshLogoStatsIfVisible();
      }
    }

    if (seq !== restoreLogoCacheSeq) return;
    refreshLogoStatsIfVisible();
    if (!cachedAny) return;
    invalidateChannelOrderCache();
    invalidateEpgSourceCache();
    if (state.currentSourceId) {
      await fetchEPG({ forceReload: true, skipScrollToNow: true });
    }
    if (document.getElementById("settingsOverlay")?.classList.contains("active")) {
      renderChannelOrderList();
      refreshLogoStatsIfVisible();
    }
  } catch (err) {
    console.warn("[Logos] ensureRestoredLogosCached hiba:", err);
  } finally {
    if (wakeLockAcquired) {
      setSyncWakeLock(false).catch(() => {});
    }
  }
}

function renderChannelLogoPreview(previewEl, ch, options = {}) {
  if (!previewEl) return;

  const rawUrl = (ch.customIcon || ch.icon || "").trim();
  const cachedSrc = (ch.cachedIcon || "").trim();

  if (cachedSrc) {
    setLogoPreviewImg(previewEl, cachedSrc, () => {
      previewEl.innerHTML = getTvPlaceholderHtml();
    });
    return;
  }

  if (rawUrl && resolvedChannelLogoCache.has(rawUrl)) {
    const dataUri = resolvedChannelLogoCache.get(rawUrl);
    syncCachedLogoToEpgState(ch, dataUri);
    setLogoPreviewImg(previewEl, dataUri);
    if (options.rerenderEpg) renderEPG({ preserveScroll: true });
    return;
  }

  // Never automatically download external HTTP/HTTPS logos while browsing Settings -> Channels.
  if (
    options.immediate &&
    rawUrl &&
    (rawUrl.startsWith("http://") || rawUrl.startsWith("https://"))
  ) {
    previewEl.innerHTML = getTvPlaceholderHtml();
    invoke("cache_logo", { url: rawUrl })
      .then((dataUri) => {
        const currentUrl = (ch.customIcon || ch.icon || "").trim();
        if (currentUrl !== rawUrl || !dataUri) return;
        resolvedChannelLogoCache.set(rawUrl, dataUri);
        ch.iconFailed = false;
        syncCachedLogoToEpgState(ch, dataUri);
        if (previewEl.isConnected) {
          setLogoPreviewImg(previewEl, dataUri);
        }
        if (options.rerenderEpg) {
          renderEPG({ preserveScroll: true });
        }
      })
      .catch(() => {
        ch.iconFailed = true;
      });
    return;
  }

  previewEl.innerHTML = getTvPlaceholderHtml();
}

async function applyFullChannelOrder(targetSourceId, orderedIds) {
  const idxMap = new Map(orderedIds.map((id, i) => [id, i]));
  currentChannelOrderList.sort((a, b) => {
    const ia = idxMap.has(a.id) ? idxMap.get(a.id) : Number.MAX_SAFE_INTEGER;
    const ib = idxMap.has(b.id) ? idxMap.get(b.id) : Number.MAX_SAFE_INTEGER;
    return ia - ib;
  });

  await invoke("save_channel_order", {
    sourceId: targetSourceId,
    order: orderedIds,
  });

  if (targetSourceId !== state.currentSourceId) {
    invalidateEpgSourceCache(targetSourceId);
  } else if (state.currentSourceId !== "__ALL_FAVORITES__") {
    invalidateEpgSourceCache("__ALL_FAVORITES__");
  }

  if (targetSourceId === state.currentSourceId) {
    if (state.epgData.rawChannels) {
      state.epgData.rawChannels.sort((a, b) => {
        if (
          state.currentSourceId !== "__ALL_FAVORITES__" &&
          a.isFavorite !== b.isFavorite
        ) {
          return a.isFavorite ? -1 : 1;
        }
        const ia = idxMap.has(a.id) ? idxMap.get(a.id) : Number.MAX_SAFE_INTEGER;
        const ib = idxMap.has(b.id) ? idxMap.get(b.id) : Number.MAX_SAFE_INTEGER;
        return ia - ib;
      });
    }
    applyActiveSortToEpgChannels();
    renderEPG();
  } else if (state.currentSourceId === "__ALL_FAVORITES__") {
    state.settingsEpgDirty = true;
  }
}

export function updateSortUiForSource() {
  const select = document.getElementById("channelOrderSourceSelect");
  const targetSourceId = select ? select.value : state.currentSourceId;
  const sourceAzBtn = document.getElementById("sortChannelsSourceAzBtn");
  if (sourceAzBtn) {
    sourceAzBtn.classList.toggle(
      "u-hidden",
      targetSourceId !== "__ALL_FAVORITES__",
    );
  }
}

export async function loadChannelSortPresetsDropdown() {
  const sourceSelect = document.getElementById("channelOrderSourceSelect");
  const targetSourceId = sourceSelect ? sourceSelect.value : state.currentSourceId;
  const presetSelect = document.getElementById("channelSortPresetSelect");
  const renameBtn = document.getElementById("renameChannelSortPresetBtn");
  const deleteBtn = document.getElementById("deleteChannelSortPresetBtn");
  if (!presetSelect) return;

  presetSelect.innerHTML = `<option value="">${t("sort_preset_default")}</option>`;
  if (renameBtn) renameBtn.disabled = true;
  if (deleteBtn) deleteBtn.disabled = true;

  if (!targetSourceId) return;

  try {
    currentSettingsPresets = await invoke("get_sort_presets", {
      sourceId: targetSourceId,
    });
    currentSettingsPresets.forEach((p) => {
      const opt = document.createElement("option");
      opt.value = p.id;
      opt.textContent = p.name;
      presetSelect.appendChild(opt);
    });
  } catch (err) {
    console.error("Failed to load sort presets:", err);
  }
}

export function loadChannelOrderSourcesDropdown() {
  const select = document.getElementById("channelOrderSourceSelect");
  if (!select) return;
  const prevVal = select.value;
  select.innerHTML = "";
  if (state.sources.length > 0) {
    const allFavOpt = document.createElement("option");
    allFavOpt.value = "__ALL_FAVORITES__";
    allFavOpt.textContent = t("all_favorites_source");
    select.appendChild(allFavOpt);
  }
  state.sources.forEach((s) => {
    const opt = document.createElement("option");
    opt.value = s.id;
    opt.textContent = `${s.name} [${s.countryCode || "HU"}]`;
    select.appendChild(opt);
  });
  if (prevVal && Array.from(select.options).some((o) => o.value === prevVal)) {
    select.value = prevVal;
  } else if (state.currentSourceId) {
    select.value = state.currentSourceId;
  } else if (state.sources.length > 0) {
    select.value = "__ALL_FAVORITES__";
  }
  select.onchange = () => {
    updateSortUiForSource();
    loadChannelSortPresetsDropdown();
    renderChannelOrderList();
  };
  updateSortUiForSource();
}

function initChannelSortHandlers() {
const presetSelectEl = document.getElementById("channelSortPresetSelect");
if (presetSelectEl) {
  presetSelectEl.onchange = async () => {
    const presetId = parseInt(presetSelectEl.value, 10);
    const renameBtn = document.getElementById("renameChannelSortPresetBtn");
    const deleteBtn = document.getElementById("deleteChannelSortPresetBtn");
    if (renameBtn) renameBtn.disabled = !presetSelectEl.value;
    if (deleteBtn) deleteBtn.disabled = !presetSelectEl.value;

    if (!presetId) return;
    const preset = currentSettingsPresets.find((p) => p.id === presetId);
    if (!preset || !preset.channelOrder) return;
    if (currentChannelOrderList.length === 0) return;

    const order = preset.channelOrder;
    const sorted = [...currentChannelOrderList].sort((a, b) => {
      const idxA = order.indexOf(a.id);
      const idxB = order.indexOf(b.id);
      if (idxA === -1 && idxB === -1) return 0;
      if (idxA === -1) return 1;
      if (idxB === -1) return -1;
      return idxA - idxB;
    });

    const select = document.getElementById("channelOrderSourceSelect");
    const targetSourceId = select ? select.value : state.currentSourceId;
    const newOrder = sorted.map((c) => c.id);

    await applyFullChannelOrder(targetSourceId, newOrder);
    await renderChannelOrderList();
  };
}

const savePresetBtn = document.getElementById("saveChannelSortPresetBtn");
if (savePresetBtn) {
  savePresetBtn.onclick = async () => {
    const sourceSelect = document.getElementById("channelOrderSourceSelect");
    const targetSourceId = sourceSelect ? sourceSelect.value : state.currentSourceId;
    if (!targetSourceId) return;

    if (currentChannelOrderList.length === 0) return;

    const name = await showPrompt(
      t("prompt_save_preset_title"),
      t("prompt_save_preset_msg"),
    );
    if (!name) return;

    const order = currentChannelOrderList.map((c) => c.id);
    try {
      const newPreset = await invoke("save_sort_preset", {
        sourceId: targetSourceId,
        name,
        order,
      });
      await loadChannelSortPresetsDropdown();
      const presetSelect = document.getElementById("channelSortPresetSelect");
      if (presetSelect) {
        presetSelect.value = newPreset.id;
        const renameBtn = document.getElementById("renameChannelSortPresetBtn");
        const deleteBtn = document.getElementById("deleteChannelSortPresetBtn");
        if (renameBtn) renameBtn.disabled = false;
        if (deleteBtn) deleteBtn.disabled = false;
      }
      if (targetSourceId === state.currentSourceId) {
        await updateHeaderSortDropdown();
      }
    } catch (err) {
      await showAlert(t("alert_error_title"), String(err));
    }
  };
}

const renamePresetBtn = document.getElementById("renameChannelSortPresetBtn");
if (renamePresetBtn) {
  renamePresetBtn.onclick = async () => {
    const presetSelect = document.getElementById("channelSortPresetSelect");
    const presetId = parseInt(presetSelect.value, 10);
    if (!presetId) return;
    const preset = currentSettingsPresets.find((p) => p.id === presetId);
    if (!preset) return;

    const newName = await showPrompt(
      t("prompt_rename_preset_title"),
      t("prompt_rename_preset_msg"),
      preset.name,
    );
    if (!newName || newName === preset.name) return;

    try {
      await invoke("rename_sort_preset", {
        presetId,
        newName,
      });
      preset.name = newName;
      await loadChannelSortPresetsDropdown();
      if (presetSelect) presetSelect.value = presetId;
      const targetSourceId = document.getElementById(
        "channelOrderSourceSelect",
      ).value;
      if (targetSourceId === state.currentSourceId) {
        await updateHeaderSortDropdown();
      }
    } catch (err) {
      await showAlert(t("alert_error_title"), String(err));
    }
  };
}

const deletePresetBtn = document.getElementById("deleteChannelSortPresetBtn");
if (deletePresetBtn) {
  deletePresetBtn.onclick = async () => {
    const presetSelect = document.getElementById("channelSortPresetSelect");
    const presetId = parseInt(presetSelect.value, 10);
    if (!presetId) return;
    const preset = currentSettingsPresets.find((p) => p.id === presetId);
    if (!preset) return;

    const confirmed = await showConfirm(
      t("confirm_delete_preset_title"),
      t("confirm_delete_preset_msg", { name: preset.name }),
    );
    if (!confirmed) return;

    try {
      await invoke("delete_sort_preset", { presetId });
      await loadChannelSortPresetsDropdown();
      const targetSourceId = document.getElementById(
        "channelOrderSourceSelect",
      ).value;
      if (targetSourceId === state.currentSourceId) {
        await updateHeaderSortDropdown();
      }
    } catch (err) {
      await showAlert(t("alert_error_title"), String(err));
    }
  };
}

const sortAzBtn = document.getElementById("sortChannelsAzBtn");
if (sortAzBtn) {
  sortAzBtn.onclick = async () => {
    if (currentChannelOrderList.length === 0) return;

    const locale = getCurrentLang() === "hungarian" ? "hu" : "en";
    const sorted = [...currentChannelOrderList].sort((a, b) =>
      (a.name || "").localeCompare(b.name || "", locale, LOCALE_COMPARE_OPTIONS),
    );

    const select = document.getElementById("channelOrderSourceSelect");
    const targetSourceId = select ? select.value : state.currentSourceId;
    const newOrder = sorted.map((c) => c.id);

    await applyFullChannelOrder(targetSourceId, newOrder);
    await renderChannelOrderList();
  };
}

const sortSourceAzBtn = document.getElementById("sortChannelsSourceAzBtn");
if (sortSourceAzBtn) {
  sortSourceAzBtn.onclick = async () => {
    if (currentChannelOrderList.length === 0) return;

    const locale = getCurrentLang() === "hungarian" ? "hu" : "en";
    const select = document.getElementById("channelOrderSourceSelect");
    const targetSourceId = select ? select.value : state.currentSourceId;

    const sorted = [...currentChannelOrderList].sort((a, b) => {
      const srcA = a.sourceName || a.countryCode || a.sourceId || targetSourceId || "";
      const srcB = b.sourceName || b.countryCode || b.sourceId || targetSourceId || "";
      const srcCmp = srcA.localeCompare(srcB, locale, LOCALE_COMPARE_OPTIONS);
      if (srcCmp !== 0) return srcCmp;
      return (a.name || "").localeCompare(b.name || "", locale, LOCALE_COMPARE_OPTIONS);
    });

    const newOrder = sorted.map((c) => c.id);

    await applyFullChannelOrder(targetSourceId, newOrder);
    await renderChannelOrderList();
  };
}
}

let channelOrderRenderSeq = 0;
const channelOrderBoundScrollEls = new WeakSet();
let channelOrderResizeBound = false;

let channelOrderVirtual = {
  filtered: [],
  sourceChannels: [],
  targetSourceId: "",
  filterMode: "",
  searchQuery: "",
  rowHeight: 126,
  container: null,
  contentArea: null,
  canvas: null,
  mounted: new Map(),
  pinnedId: null,
  scrollEl: null,
  rafId: null,
};

function setupChannelOrderPointerDrag(
  item,
  handle,
  ch,
  getFilteredIdx,
  commitReorder,
) {
  handle.addEventListener("pointerdown", (e) => {
    if (isAndroid() || e.button !== 0) return;
    const fromIdx = getFilteredIdx();
    if (fromIdx < 0) return;

    channelOrderVirtual.pinnedId = ch.id;
    item.classList.add("dragging");
    let hoverIdx = fromIdx;
    try {
      handle.setPointerCapture(e.pointerId);
    } catch (_err) {}

    const onPointerMove = (moveEvent) => {
      const canvas = channelOrderVirtual.canvas;
      if (!canvas) return;
      const rect = canvas.getBoundingClientRect();
      const rawIdx = Math.floor(
        (moveEvent.clientY - rect.top) / channelOrderVirtual.rowHeight,
      );
      hoverIdx = Math.max(
        0,
        Math.min(channelOrderVirtual.filtered.length - 1, rawIdx),
      );
      item.style.zIndex = "5";
      item.style.top = `${hoverIdx * channelOrderVirtual.rowHeight}px`;
    };

    const onPointerUp = async (upEvent) => {
      document.removeEventListener("pointermove", onPointerMove);
      document.removeEventListener("pointerup", onPointerUp);
      document.removeEventListener("pointercancel", onPointerUp);

      try {
        handle.releasePointerCapture(upEvent.pointerId);
      } catch (_err) {}

      item.classList.remove("dragging");
      item.style.zIndex = "";
      channelOrderVirtual.pinnedId = null;

      if (hoverIdx !== fromIdx) {
        await commitReorder(fromIdx, hoverIdx);
      } else {
        updateChannelOrderVirtualWindow();
      }
    };

    document.addEventListener("pointermove", onPointerMove);
    document.addEventListener("pointerup", onPointerUp);
    document.addEventListener("pointercancel", onPointerUp);
  });
}

let channelFilterMode = "all";
let channelSearchQuery = "";
const channelOrderSourceCache = new Map();

export function invalidateChannelOrderCache(sourceId = null) {
  if (sourceId) {
    channelOrderSourceCache.delete(sourceId);
  } else {
    channelOrderSourceCache.clear();
  }
}

function initChannelFilterHandlers() {
const channelSearchInput = document.getElementById("channelOrderSearchInput");
const channelClearBtn = document.getElementById("channelOrderClearSearchBtn");
if (channelSearchInput) {
  attachLiveSearchInput({
    input: channelSearchInput,
    clearBtn: channelClearBtn,
    debounceMs: 300,
    onFilter: (q) => {
      channelSearchQuery = q.toLowerCase().trim();
      renderChannelOrderList();
    },
  });
}

["all", "active", "fav", "hidden"].forEach((mode) => {
  const btnId =
    mode === "all"
      ? "filterChanAll"
      : mode === "active"
        ? "filterChanActive"
        : mode === "fav"
          ? "filterChanFav"
          : "filterChanHidden";
  const btn = document.getElementById(btnId);
  if (btn) {
    btn.onclick = () => {
      channelFilterMode = mode;
      document
        .querySelectorAll(".btn-filter-channel")
        .forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      renderChannelOrderList();
    };
  }
});
}

let channelOrderVirtualRenderItemFn = null;

function resolveChannelOrderScrollEl(container, contentArea) {
  if (!container) return contentArea || null;
  try {
    const oy = window.getComputedStyle(container).overflowY;
    if (oy === "auto" || oy === "scroll") {
      return container;
    }
  } catch (_) {}
  return contentArea || container;
}

function scheduleChannelOrderVirtualRefresh() {
  if (channelOrderVirtual.rafId !== null) return;
  channelOrderVirtual.rafId = requestAnimationFrame(() => {
    channelOrderVirtual.rafId = null;
    updateChannelOrderVirtualWindow();
  });
}

function updateChannelOrderVirtualWindow() {
  const vs = channelOrderVirtual;
  if (!vs.canvas || !channelOrderVirtualRenderItemFn) return;
  const total = vs.filtered.length;
  if (total === 0) return;

  const scrollEl =
    resolveChannelOrderScrollEl(vs.container, vs.contentArea) || vs.scrollEl;
  if (!scrollEl) return;
  vs.scrollEl = scrollEl;

  const containerRect = vs.canvas.getBoundingClientRect();
  const scrollRect = scrollEl.getBoundingClientRect();
  const relTop = Math.max(0, scrollRect.top - containerRect.top);
  const viewH = scrollEl.clientHeight || 600;
  const rowH = vs.rowHeight;
  const OVERSCAN = 6;

  const startIdx = Math.max(0, Math.floor(relTop / rowH) - OVERSCAN);
  const endIdx = Math.min(total - 1, Math.floor((relTop + viewH) / rowH) + OVERSCAN);

  const keepIdxById = new Map();
  for (let i = startIdx; i <= endIdx; i++) {
    keepIdxById.set(vs.filtered[i].id, i);
  }
  if (vs.pinnedId) {
    const pIdx = vs.filtered.findIndex((c) => c.id === vs.pinnedId);
    if (pIdx !== -1 && !keepIdxById.has(vs.pinnedId)) {
      keepIdxById.set(vs.pinnedId, pIdx);
    }
  }

  for (const [id, el] of vs.mounted.entries()) {
    if (!keepIdxById.has(id)) {
      el.remove();
      vs.mounted.delete(id);
    }
  }

  const frag = document.createDocumentFragment();
  for (const [id, idx] of keepIdxById.entries()) {
    let el = vs.mounted.get(id);
    if (!el) {
      el = channelOrderVirtualRenderItemFn(vs.filtered[idx], idx);
      el.style.position = "absolute";
      el.style.left = "0";
      el.style.right = "0";
      el.style.marginBottom = "0";
      el.style.top = `${idx * rowH}px`;
      vs.mounted.set(id, el);
      frag.appendChild(el);
    } else if (vs.pinnedId !== id) {
      el.style.top = `${idx * rowH}px`;
      const idxEl = el.querySelector(".order-index");
      if (idxEl) idxEl.textContent = idx + 1;
    }
  }
  if (frag.childNodes.length > 0) {
    vs.canvas.appendChild(frag);
  }
}

export async function renderChannelOrderList() {
  const seq = ++channelOrderRenderSeq;
  const select = document.getElementById("channelOrderSourceSelect");
  const targetSourceId =
    select?.value ||
    (state.currentSourceId && state.currentSourceId !== "__ALL_FAVORITES__"
      ? state.currentSourceId
      : state.sources.length > 0
        ? state.sources[0].id
        : "");
  const container = document.getElementById("channelOrderList");
  const contentArea = document.querySelector(".settings-content-area");
  if (!container) return;

  if (!targetSourceId) {
    channelOrderVirtual.filtered = [];
    channelOrderVirtual.canvas = null;
    channelOrderVirtual.mounted.clear();
    container.innerHTML = `<p class="empty-list-message">${t("no_sources_available")}</p>`;
    return;
  }

  const isSameView =
    targetSourceId === channelOrderVirtual.targetSourceId &&
    channelFilterMode === channelOrderVirtual.filterMode &&
    channelSearchQuery === channelOrderVirtual.searchQuery;
  const savedContainerScroll = isSameView ? container.scrollTop : 0;
  const savedContentAreaScroll =
    isSameView && contentArea ? contentArea.scrollTop : 0;

  let sourceChannels = [];
  if (
    targetSourceId === state.currentSourceId &&
    state.epgData &&
    state.epgData.channels &&
    state.epgData.channels.length > 0
  ) {
    sourceChannels = state.epgData.rawChannels || state.epgData.channels;
  } else if (channelOrderSourceCache.has(targetSourceId)) {
    sourceChannels = channelOrderSourceCache.get(targetSourceId);
  } else {
    channelOrderVirtual.filtered = [];
    channelOrderVirtual.canvas = null;
    channelOrderVirtual.mounted.clear();
    container.innerHTML = `<p class="empty-list-message"><span class="spinner-small"></span> ${escapeHtml(t("status_loading"))}</p>`;
    try {
      const channels = await invoke("get_source_channels", {
        sourceId: targetSourceId,
      });
      if (seq !== channelOrderRenderSeq) return;
      sourceChannels = channels || [];
      channelOrderSourceCache.set(targetSourceId, sourceChannels);
    } catch (err) {
      if (seq !== channelOrderRenderSeq) return;
      console.error("Failed to load channels for order list:", err);
      sourceChannels = [];
    }
  }

  if (seq !== channelOrderRenderSeq) return;

  if (SearchUtils) {
    for (const ch of sourceChannels) {
      if (ch._normName === undefined) {
        ch._normName = SearchUtils.normalizeText(ch.name || "");
        ch._normOrig = ch.originalName ? SearchUtils.normalizeText(ch.originalName) : "";
        ch._normSrc = ch.sourceName ? SearchUtils.normalizeText(ch.sourceName) : "";
      }
    }
  }

  currentChannelOrderList = sourceChannels;
  channelOrderVirtual.mounted.clear();
  channelOrderVirtual.canvas = null;
  container.innerHTML = "";

  if (sourceChannels.length === 0) {
    container.innerHTML = `<p class="empty-list-message">${t("no_channels_in_source")}</p>`;
    return;
  }

  const channelOrderQuery =
    channelSearchQuery && SearchUtils
      ? SearchUtils.prepareQuery(channelSearchQuery)
      : null;

  const filteredChannels = sourceChannels.filter((ch) => {
    if (channelFilterMode === "active" && ch.isHidden) return false;
    if (channelFilterMode === "fav" && !ch.isFavorite) return false;
    if (channelFilterMode === "hidden" && !ch.isHidden) return false;
    if (channelSearchQuery) {
      const nameMatch = channelOrderQuery
        ? SearchUtils.matchPrepared(ch._normName || ch.name || "", channelOrderQuery) ||
          (ch.originalName &&
            SearchUtils.matchPrepared(ch._normOrig || ch.originalName, channelOrderQuery)) ||
          (ch.sourceName &&
            SearchUtils.matchPrepared(ch._normSrc || ch.sourceName, channelOrderQuery))
        : fuzzySearchMatch(ch.name, channelSearchQuery);
      const idMatch = String(ch.id || "")
        .toLowerCase()
        .includes(channelSearchQuery);
      if (!nameMatch && !idMatch) return false;
    }
    return true;
  });

  if (filteredChannels.length === 0) {
    container.innerHTML = `<p class="empty-list-message empty-list-message--padded">${t("no_channels_match_filter")}</p>`;
    return;
  }

  const commitReorder = async (fromFilteredIdx, toFilteredIdx) => {
    if (
      fromFilteredIdx < 0 ||
      toFilteredIdx < 0 ||
      fromFilteredIdx >= filteredChannels.length ||
      toFilteredIdx >= filteredChannels.length ||
      fromFilteredIdx === toFilteredIdx
    ) {
      return;
    }
    const visibleBefore = filteredChannels.map((c) => c.id);
    const [moved] = filteredChannels.splice(fromFilteredIdx, 1);
    filteredChannels.splice(toFilteredIdx, 0, moved);
    const reorderedIds = filteredChannels.map((c) => c.id);

    let newOrder = [];
    if (channelFilterMode === "all" && !channelSearchQuery) {
      newOrder = reorderedIds;
    } else {
      const visibleSet = new Set(visibleBefore);
      let visCursor = 0;
      newOrder = sourceChannels.map((c) =>
        visibleSet.has(c.id) ? reorderedIds[visCursor++] : c.id,
      );
    }

    await applyFullChannelOrder(targetSourceId, newOrder);
    renderChannelOrderList();
  };

  const buildOrderRowItem = (ch, idx) => {
    const actualSourceId =
      ch.sourceId ||
      (ch.id.includes("::") ? ch.id.split("::")[0] : targetSourceId);
    const actualChannelId = ch.id.includes("::")
      ? ch.id.split("::").slice(1).join("::")
      : ch.id;

    const item = document.createElement("div");
    const isFav = !!ch.isFavorite;
    const isHidden = !!ch.isHidden;
    item.className = `channel-order-item ${isFav ? "is-fav" : ""} ${isHidden ? "is-hidden" : ""}`;
    item.dataset.channelId = ch.id;
    item.dataset.sourceId = actualSourceId;
    item.dataset.sourceName = ch.sourceName || ch.countryCode || actualSourceId;

    const sourceBadgeText = ch.sourceName || ch.countryCode || actualSourceId;
    const sourceBadgeHtml =
      targetSourceId === "__ALL_FAVORITES__" || ch.sourceName
        ? `<span class="channel-order-source-badge" title="${escapeHtml(sourceBadgeText)}">${escapeHtml(sourceBadgeText)}</span>`
        : "";

    item.innerHTML = `
            <div class="channel-item-main">
              <span class="drag-handle" title="${escapeHtml(t("channels_drag_hint"))}">${iconHtml("grip-vertical", 16)}</span>
              <span class="order-index">${idx + 1}</span>
              <div class="channel-order-logo-preview"></div>
              <span class="channel-order-name" title="${escapeHtml(ch.name)}">${escapeHtml(ch.name)}</span>
              ${sourceBadgeHtml}
              <span class="channel-tag">ID: ${escapeHtml(actualChannelId)}</span>
              ${isHidden ? `<span class="badge-hidden">${escapeHtml(t("channel_hidden_badge"))}</span>` : ""}
              <button class="btn-channel-fav ${isFav ? "active" : ""}" title="${escapeHtml(isFav ? t("channel_fav_toggle_on") : t("channel_fav_toggle_off"))}">${iconHtml(isFav ? "star-filled" : "star", 17)}</button>
              <button class="btn-channel-hide ${isHidden ? "is-hidden" : ""}" title="${escapeHtml(isHidden ? t("channel_unhide_toggle") : t("channel_hide_toggle"))}">
                ${iconHtml(isHidden ? "eye-off" : "eye", 16)}
              </button>
              <div class="channel-reorder-btns">
                <button class="btn-order-arrow btn-up" title="${escapeHtml(t("btn_move_up"))}">${iconHtml("caret-up-filled", 13)}</button>
                <button class="btn-order-arrow btn-down" title="${escapeHtml(t("btn_move_down"))}">${iconHtml("caret-down-filled", 13)}</button>
              </div>
            </div>
            <div class="channel-edit-fields-container">
              <div class="channel-rename-row">
                <span class="channel-rename-label">${escapeHtml(t("channel_name_label"))}</span>
                <input type="text" class="channel-rename-input" placeholder="${escapeHtml(t("channel_name_placeholder"))}" value="${escapeHtml(ch.customName || "")}" />
                <div class="channel-edit-fields-actions">
                  <button class="btn-logo-action btn-channel-data-save btn btn-green">${escapeHtml(t("btn_rename_save"))}</button>
                  ${ch.customName || ch.customIcon ? `<button class="btn-logo-action btn-channel-data-reset btn btn-red btn-icon-only" title="${escapeHtml(t("btn_rename_reset"))}">${iconHtml("x", 13)}</button>` : ""}
                </div>
              </div>
              <div class="channel-logo-row">
                <span class="channel-logo-label">${escapeHtml(t("channel_logo_label"))}</span>
                <div class="channel-edit-input-group">
                  <input type="text" class="channel-logo-input" placeholder="${escapeHtml(t("channel_logo_placeholder"))}" value="${escapeHtml(ch.customIcon || "")}" />
                  <button type="button" class="btn btn-blue btn-icon-only btn-channel-logo-search" title="${escapeHtml(t("btn_search_logo_title"))}">${iconHtml("photo-search", 15)}</button>
                </div>
              </div>
            </div>
          `;

    renderChannelLogoPreview(item.querySelector(".channel-order-logo-preview"), ch);

    item.querySelector(".btn-channel-fav").onclick = async (e) => {
      e.stopPropagation();
      const newFav = await invoke("toggle_channel_favorite", {
        sourceId: actualSourceId,
        channelId: actualChannelId,
      });
      ch.isFavorite = newFav;
      invalidateEpgSourceCache(actualSourceId);
      if (targetSourceId === "__ALL_FAVORITES__" && !newFav) {
        sourceChannels = sourceChannels.filter((c) => c.id !== ch.id);
      }
      if (state.currentSourceId === targetSourceId) {
        if (state.currentSourceId === "__ALL_FAVORITES__" && !newFav) {
          if (state.epgData.rawChannels) {
            state.epgData.rawChannels = state.epgData.rawChannels.filter(
              (c) => c.id !== ch.id,
            );
          }
          state.epgData.channels = state.epgData.channels.filter((c) => c.id !== ch.id);
        } else {
          const liveCh = state.epgData.channels.find((c) => c.id === ch.id);
          if (liveCh) liveCh.isFavorite = newFav;
          if (state.epgData.rawChannels) {
            const rawCh = state.epgData.rawChannels.find((c) => c.id === ch.id);
            if (rawCh) rawCh.isFavorite = newFav;
          }
        }
        applyActiveSortToEpgChannels();
        renderEPG({ preserveScroll: true });
      } else if (state.currentSourceId === "__ALL_FAVORITES__") {
        state.settingsEpgDirty = true;
      }
      renderChannelOrderList();
    };

    item.querySelector(".btn-channel-hide").onclick = async (e) => {
      e.stopPropagation();
      const newHidden = await invoke("toggle_channel_hidden", {
        sourceId: actualSourceId,
        channelId: actualChannelId,
      });
      ch.isHidden = newHidden;
      invalidateEpgSourceCache(actualSourceId);
      if (targetSourceId === state.currentSourceId) {
        const liveCh = state.epgData.channels.find((c) => c.id === ch.id);
        if (liveCh) liveCh.isHidden = newHidden;
        if (state.epgData.rawChannels) {
          const rawCh = state.epgData.rawChannels.find((c) => c.id === ch.id);
          if (rawCh) rawCh.isHidden = newHidden;
        }
        applyActiveSortToEpgChannels();
        renderEPG({ preserveScroll: true });
      } else if (state.currentSourceId === "__ALL_FAVORITES__") {
        state.settingsEpgDirty = true;
      }
      renderChannelOrderList();
    };

    const logoInput = item.querySelector(".channel-logo-input");
    const renameInput = item.querySelector(".channel-rename-input");
    const logoSearchBtn = item.querySelector(".btn-channel-logo-search");

    const saveBoth = async () => {
      const newName = renameInput.value.trim();
      const newLogo = logoInput.value.trim();

      await invoke("rename_channel", {
        sourceId: actualSourceId,
        channelId: actualChannelId,
        name: newName,
      });
      const savedLogo =
        (await invoke("set_channel_logo", {
          sourceId: actualSourceId,
          channelId: actualChannelId,
          logoUrl: newLogo,
        })) ?? newLogo;

      logoInput.value = savedLogo;
      ch.customName = newName || null;
      ch.customIcon = savedLogo || null;
      ch.cachedIcon = null;
      ch.iconFailed = false;
      ch._normName = SearchUtils
        ? SearchUtils.normalizeText(ch.customName || ch.originalName || ch.name || "")
        : (ch.customName || ch.originalName || ch.name || "").toLowerCase();
      invalidateEpgSourceCache(actualSourceId);

      if (targetSourceId === state.currentSourceId) {
        const liveCh = state.epgData.channels.find((c) => c.id === ch.id);
        const rawCh = state.epgData.rawChannels
          ? state.epgData.rawChannels.find((c) => c.id === ch.id)
          : null;
        if (liveCh) {
          liveCh.customName = ch.customName;
          liveCh.name = ch.customName || liveCh.originalName || liveCh.name;
          liveCh.customIcon = ch.customIcon;
          liveCh.cachedIcon = null;
        }
        if (rawCh) {
          rawCh.customName = ch.customName;
          rawCh.name = ch.customName || rawCh.originalName || rawCh.name;
          rawCh.customIcon = ch.customIcon;
          rawCh.cachedIcon = null;
        }
        applyActiveSortToEpgChannels();
        renderEPG({ preserveScroll: true });
      } else if (state.currentSourceId === "__ALL_FAVORITES__") {
        state.settingsEpgDirty = true;
      }

      const nameSpan = item.querySelector(".channel-order-name");
      if (nameSpan) {
        nameSpan.textContent = ch.customName || ch.originalName || ch.name;
        nameSpan.title = ch.customName || ch.originalName || ch.name;
      }
      const logoPreview = item.querySelector(".channel-order-logo-preview");
      if (logoPreview) {
        renderChannelLogoPreview(logoPreview, ch, {
          immediate: true,
          rerenderEpg: targetSourceId === state.currentSourceId,
        });
      }
      const actionsWrap = item.querySelector(".channel-edit-fields-actions");
      if (actionsWrap) {
        actionsWrap.innerHTML = `
                <button class="btn-logo-action btn-channel-data-save btn btn-green">${t("btn_rename_save")}</button>
                ${ch.customName || ch.customIcon ? `<button class="btn-logo-action btn-channel-data-reset btn btn-red btn-icon-only" title="${escapeHtml(t("btn_rename_reset"))}">${iconHtml("x", 13)}</button>` : ""}
              `;
        const newSaveBtn = actionsWrap.querySelector(".btn-channel-data-save");
        if (newSaveBtn)
          newSaveBtn.onclick = (e) => {
            e.stopPropagation();
            saveBoth();
          };
        const newResetBtn = actionsWrap.querySelector(".btn-channel-data-reset");
        if (newResetBtn)
          newResetBtn.onclick = (e) => {
            e.stopPropagation();
            resetBoth();
          };
      }
    };

    const resetBoth = async () => {
      await invoke("rename_channel", {
        sourceId: actualSourceId,
        channelId: actualChannelId,
        name: "",
      });
      await invoke("set_channel_logo", {
        sourceId: actualSourceId,
        channelId: actualChannelId,
        logoUrl: "",
      });

      ch.customName = null;
      ch.customIcon = null;
      ch.cachedIcon = null;
      ch.iconFailed = false;
      ch._normName = SearchUtils
        ? SearchUtils.normalizeText(ch.originalName || ch.name || "")
        : (ch.originalName || ch.name || "").toLowerCase();
      invalidateEpgSourceCache(actualSourceId);

      if (targetSourceId === state.currentSourceId) {
        const liveCh = state.epgData.channels.find((c) => c.id === ch.id);
        if (liveCh) {
          liveCh.customName = null;
          liveCh.name = liveCh.originalName || liveCh.name;
          liveCh.customIcon = null;
          liveCh.cachedIcon = null;
        }
        if (state.epgData.rawChannels) {
          const rawCh = state.epgData.rawChannels.find((c) => c.id === ch.id);
          if (rawCh) {
            rawCh.customName = null;
            rawCh.name = rawCh.originalName || rawCh.name;
            rawCh.customIcon = null;
            rawCh.cachedIcon = null;
          }
        }
        applyActiveSortToEpgChannels();
        renderEPG({ preserveScroll: true });
      } else if (state.currentSourceId === "__ALL_FAVORITES__") {
        state.settingsEpgDirty = true;
      }

      renameInput.value = "";
      logoInput.value = "";
      const nameSpan = item.querySelector(".channel-order-name");
      if (nameSpan) {
        nameSpan.textContent = ch.originalName || ch.name;
        nameSpan.title = ch.originalName || ch.name;
      }
      const logoPreview = item.querySelector(".channel-order-logo-preview");
      if (logoPreview) {
        renderChannelLogoPreview(logoPreview, ch, {
          immediate: true,
          rerenderEpg: targetSourceId === state.currentSourceId,
        });
      }
      const actionsWrap = item.querySelector(".channel-edit-fields-actions");
      if (actionsWrap) {
        actionsWrap.innerHTML = `
                <button class="btn-logo-action btn-channel-data-save btn btn-green">${t("btn_rename_save")}</button>
              `;
        const newSaveBtn = actionsWrap.querySelector(".btn-channel-data-save");
        if (newSaveBtn)
          newSaveBtn.onclick = (e) => {
            e.stopPropagation();
            saveBoth();
          };
      }
    };

    if (logoSearchBtn) {
      logoSearchBtn.onclick = async (e) => {
        e.stopPropagation();
        const queryName =
          renameInput.value.trim() ||
          ch.customName ||
          ch.originalName ||
          ch.name;
        const srcObj = state.sources.find((s) => s.id === actualSourceId);
        const country =
          ch.countryCode || (srcObj ? srcObj.countryCode : null) || "HU";
        const selectedUrl = await openLogoSearchModal(queryName, country);
        if (selectedUrl) {
          logoInput.value = selectedUrl;
          saveBoth();
        }
      };
    }

    const saveBtn = item.querySelector(".btn-channel-data-save");
    if (saveBtn)
      saveBtn.onclick = (e) => {
        e.stopPropagation();
        saveBoth();
      };

    const resetBtn = item.querySelector(".btn-channel-data-reset");
    if (resetBtn)
      resetBtn.onclick = (e) => {
        e.stopPropagation();
        resetBoth();
      };

    renameInput.onkeydown = (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        saveBoth();
      }
    };

    logoInput.onkeydown = (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        saveBoth();
      }
    };

    item.querySelector(".btn-up").onclick = (e) => {
      e.stopPropagation();
      const curIdx = filteredChannels.findIndex((c) => c.id === ch.id);
      if (curIdx > 0) {
        commitReorder(curIdx, curIdx - 1);
      }
    };

    item.querySelector(".btn-down").onclick = (e) => {
      e.stopPropagation();
      const curIdx = filteredChannels.findIndex((c) => c.id === ch.id);
      if (curIdx !== -1 && curIdx < filteredChannels.length - 1) {
        commitReorder(curIdx, curIdx + 1);
      }
    };

    const handle = item.querySelector(".drag-handle");
    setupChannelOrderPointerDrag(
      item,
      handle,
      ch,
      () => filteredChannels.findIndex((c) => c.id === ch.id),
      commitReorder,
    );

    return item;
  };

  const scrollEl = resolveChannelOrderScrollEl(container, contentArea);
  const canvas = document.createElement("div");
  canvas.className = "virtual-order-canvas";
  canvas.style.position = "relative";
  canvas.style.height = `${filteredChannels.length * channelOrderVirtual.rowHeight}px`;
  container.appendChild(canvas);

  channelOrderVirtual.filtered = filteredChannels;
  channelOrderVirtual.sourceChannels = sourceChannels;
  channelOrderVirtual.targetSourceId = targetSourceId;
  channelOrderVirtual.filterMode = channelFilterMode;
  channelOrderVirtual.searchQuery = channelSearchQuery;
  channelOrderVirtual.container = container;
  channelOrderVirtual.contentArea = contentArea;
  channelOrderVirtual.canvas = canvas;
  channelOrderVirtual.scrollEl = scrollEl;
  channelOrderVirtualRenderItemFn = buildOrderRowItem;

  [container, contentArea].forEach((el) => {
    if (el && !channelOrderBoundScrollEls.has(el)) {
      channelOrderBoundScrollEls.add(el);
      el.addEventListener("scroll", scheduleChannelOrderVirtualRefresh, {
        passive: true,
      });
    }
  });
  if (!channelOrderResizeBound) {
    channelOrderResizeBound = true;
    window.addEventListener(
      "resize",
      () => {
        if (document.querySelector("#tabPaneChannels.active")) {
          scheduleChannelOrderVirtualRefresh();
        }
      },
      { passive: true },
    );
  }

  if (isSameView) {
    if (savedContainerScroll > 0) container.scrollTop = savedContainerScroll;
    if (savedContentAreaScroll > 0 && contentArea) {
      contentArea.scrollTop = savedContentAreaScroll;
    }
  } else {
    container.scrollTop = 0;
    if (scrollEl === contentArea && contentArea) {
      contentArea.scrollTop = 0;
    }
  }

  updateChannelOrderVirtualWindow();

  const firstMounted = canvas.querySelector(".channel-order-item");
  if (firstMounted) {
    const measured = Math.ceil(firstMounted.offsetHeight) + 8;
    if (measured > 60 && Math.abs(measured - channelOrderVirtual.rowHeight) >= 2) {
      channelOrderVirtual.rowHeight = measured;
      canvas.style.height = `${filteredChannels.length * measured}px`;
      updateChannelOrderVirtualWindow();
    }
  }

  if (scrollEl && scrollEl.clientHeight === 0) {
    requestAnimationFrame(() => updateChannelOrderVirtualWindow());
  }
}

export function initChannels() {
  initChannelSortHandlers();
  initChannelFilterHandlers();

  addLanguageChangeListener(() => {
    loadChannelOrderSourcesDropdown();
    const channelsPane = document.getElementById("tabPaneChannels");
    if (channelsPane?.classList.contains("active")) {
      loadChannelSortPresetsDropdown();
      renderChannelOrderList();
    }
    const logoSelect = document.getElementById("logoSourceSelect");
    if (logoSelect) {
      populateLogoSourceSelect(logoSelect);
    }
  });

  document.getElementById("resetChannelOrderBtn").onclick = async () => {
    const select = document.getElementById("channelOrderSourceSelect");
    const targetSourceId = select.value || state.currentSourceId;
    if (!targetSourceId) return;

    await invoke("save_channel_order", {
      sourceId: targetSourceId,
      order: [],
    });
    invalidateChannelOrderCache(targetSourceId);
    invalidateEpgSourceCache(targetSourceId);
    if (targetSourceId === state.currentSourceId) {
      await fetchEPG({ forceReload: true });
    } else if (state.currentSourceId === "__ALL_FAVORITES__") {
      state.settingsEpgDirty = true;
    }
    await renderChannelOrderList();
  };
}
