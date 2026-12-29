import {
  state,
  invoke,
  isProgrammeFavorite,
  VIEW_HEIGHT_MAP,
  HORIZONTAL_SCALE_MAP,
} from "./state.js";
import { isAndroid } from "./platform.js";
import {
  isAndroidSingleColumnMode,
  isAndroidMultiViewMode,
} from "../mobile/mobile-viewport.js";
import { resetMobileChromeVisibility } from "../mobile/mobile-scroll-chrome.js";
import {
  fetchMobileEPG,
  renderMobileEPG,
  scrollMobileToNow,
  jumpMobileToEpgAiring,
  syncMobileDateSelectFromDesktop,
  syncMobileBottomBarVisibility,
  refreshMobileEpgAfterWatchlistChange,
  invalidateMobileEpgCache,
  refreshMobileFavoriteStates,
  refreshMobileCalendarBadge,
} from "../mobile/mobile-epg.js";
import { t, getCurrentLang } from "./i18n.js";
import { SearchUtils } from "../utils/search.js";
import {
  iconHtml,
  fuzzySearchMatch,
  openChannelEditModal,
  updateGridCornerButton,
  formatDayHeader,
  updateAllFavBtnState,
  updateLayoutButtonUi,
  renderEmptySourcesState,
  renderEmptyFavoritesState,
  escapeHtml,
  appendSafeImage,
  attachLiveSearchInput,
} from "./ui.js";
import { downloadSource } from "./sources.js";
import { toggleFavorite } from "./favorites.js";
import { hidePosterZoom, closeFixOverlay } from "../tmdb/tmdb.js";
import { openModal } from "./modal.js";
import { renderChannelOrderList, ensureChannelLogoCached } from "./channels.js";
import {
  detachFromModal,
  isTraktMode,
  exitTraktMode,
} from "../trakt/trakt-ui.js";
import {
  prepareCalendarMatchesForEpg,
  isOnGoogleCalendar,
} from "../google/google-ui.js";
import {
  buildCalendarEpgKey,
  getGoogleCalendarIconSvg,
} from "../google/google-calendar-utils.js";

const OVERSCAN = 2;
const UNMOUNT_MARGIN = 4;
const CHUNK_SIZE = 40;
const MAX_CACHED_EPG_SOURCES = 5;
const MAX_WINDOW_CACHE_ENTRIES = 2000;
const MAX_SINGLE_CHANNEL_CACHE = 10;
const MAX_DETACHED_WRAPPER_CACHE = 80;
const MOUNT_FRAME_BUDGET_MS = 6;
const MAX_PREWARM_CHANNELS = 400;
const PREWARM_INITIAL_DELAY_MS = 300;
const JUMP_FLASH_DURATION_MS = 10000;
const SCROLL_IDLE_MS = 120;

export function parseEPGDate(str, manualOffsetHours = 0) {
  if (!str || typeof str !== "string") return new Date(NaN);
  const trimmed = str.trim();
  const match = /^(\d{4})(\d{2})(\d{2})(\d{2})(\d{2})(\d{2})?(?:\s*(Z|[+-]\d{2}(?::?\d{2})?))?$/i.exec(
    trimmed,
  );
  if (!match) return new Date(NaN);

  const y = parseInt(match[1], 10);
  const mNum = parseInt(match[2], 10);
  const d = parseInt(match[3], 10);
  const h = parseInt(match[4], 10);
  const min = parseInt(match[5], 10);
  const sec = match[6] ? parseInt(match[6], 10) : 0;

  if (mNum < 1 || mNum > 12 || h > 23 || min > 59 || sec > 60) {
    return new Date(NaN);
  }
  const maxDay = new Date(Date.UTC(y, mNum, 0)).getUTCDate();
  if (d < 1 || d > maxDay) {
    return new Date(NaN);
  }

  let tzOffsetMin = 0;
  const tzStr = match[7];
  if (tzStr && tzStr.toUpperCase() !== "Z") {
    const sign = tzStr.charAt(0) === "-" ? -1 : 1;
    const digits = tzStr.slice(1).replace(":", "");
    const tzH = parseInt(digits.slice(0, 2), 10);
    const tzM = digits.length >= 4 ? parseInt(digits.slice(2, 4), 10) : 0;
    if (isNaN(tzH) || isNaN(tzM) || tzH > 23 || tzM > 59) {
      return new Date(NaN);
    }
    tzOffsetMin = sign * (tzH * 60 + tzM);
  }

  let utcMs = Date.UTC(y, mNum - 1, d, h, min, sec) - tzOffsetMin * 60 * 1000;

  if (manualOffsetHours) {
    utcMs += manualOffsetHours * 3600 * 1000;
  }

  return new Date(utcMs);
}

export function formatDateLabel(dateStr) {
  const date = new Date(dateStr + "T00:00:00");
  const months = t("months");
  const days = t("days");

  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const target = new Date(date);
  target.setHours(0, 0, 0, 0);
  const diffDays = Math.round((target - today) / (1000 * 60 * 60 * 24));

  let dayName = days[date.getDay()];
  if (diffDays === 0) dayName = t("day_today");
  else if (diffDays === -1) dayName = t("day_yesterday");
  else if (diffDays === 1) dayName = t("day_tomorrow");

  const dayNum = date.getDate();
  if (getCurrentLang() === "english") {
    return `${dayName} - ${months[date.getMonth()]} ${dayNum}, ${date.getFullYear()}`;
  }
  return `${dayName} - ${date.getFullYear()}. ${months[date.getMonth()]} ${dayNum}.`;
}

export async function updateHeaderSortDropdown() {
  // Header sort selector removed; channel sorting is managed in Settings -> Channels.
}

export function applyActiveSortToEpgChannels() {
  if (!state.epgData || !state.epgData.channels || state.epgData.channels.length === 0) return;
  if (!state.epgData.rawChannels) {
    state.epgData.rawChannels = [...state.epgData.channels];
  }
  state.epgData.channels = [...state.epgData.rawChannels];
}

export function formatLocalDateStr(d) {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function getLocalDayBoundsTs(dateStr) {
  const targetStr =
    dateStr && /^\d{4}-\d{2}-\d{2}$/.test(dateStr)
      ? dateStr
      : formatLocalDateStr(new Date());
  const dayStart = new Date(`${targetStr}T00:00:00`);
  const dayEnd = new Date(dayStart);
  dayEnd.setDate(dayEnd.getDate() + 1);
  return {
    dateStr: targetStr,
    dayStart,
    dayEnd,
    totalMinutes: Math.max(60, Math.round((dayEnd.getTime() - dayStart.getTime()) / 60000)),
    dayStartTs: Math.floor(dayStart.getTime() / 1000),
    dayEndTs: Math.floor(dayEnd.getTime() / 1000),
    tzOffsetSecs: -dayStart.getTimezoneOffset() * 60,
  };
}

export function computeProgrammeSpanMinutes(
  progStart,
  progStop,
  dayStart,
  totalMinutes = 1440,
) {
  const startDiffMin = Math.max(
    0,
    (progStart.getTime() - dayStart.getTime()) / 60000,
  );
  const endDiffMin = Math.min(
    totalMinutes,
    (progStop.getTime() - dayStart.getTime()) / 60000,
  );
  return {
    startDiffMin,
    endDiffMin,
    durationMin: endDiffMin - startDiffMin,
  };
}

let epgFetchGen = 0;
let cacheInvalidationGen = 0;
let renderEpoch = 0;
let searchSeq = 0;
let phase2SearchTimer = null;
let pinnedDragChannelId = null;
let activeJumpFlashTarget = null;
let jumpFlashTimer = null;

function clearActiveJumpFlash() {
  if (jumpFlashTimer !== null) {
    clearTimeout(jumpFlashTimer);
    jumpFlashTimer = null;
  }
  activeJumpFlashTarget = null;
  clearDetachedWrapperCache();
  document
    .querySelectorAll("#channelsContainer .programme.trakt-jump-flash")
    .forEach((el) => el.classList.remove("trakt-jump-flash"));
}

function setActiveJumpFlash(target) {
  clearActiveJumpFlash();
  if (!target) return;
  activeJumpFlashTarget = {
    ...target,
    expiresAt: Date.now() + JUMP_FLASH_DURATION_MS,
  };
  jumpFlashTimer = setTimeout(() => {
    clearActiveJumpFlash();
  }, JUMP_FLASH_DURATION_MS);
}

function isJumpFlashTarget(progSourceId, progChannelId, prog) {
  if (!activeJumpFlashTarget || !prog?.start) return false;
  if (
    activeJumpFlashTarget.expiresAt &&
    Date.now() >= activeJumpFlashTarget.expiresAt
  ) {
    clearActiveJumpFlash();
    return false;
  }
  return (
    activeJumpFlashTarget.sourceId === progSourceId &&
    activeJumpFlashTarget.channelId === progChannelId &&
    activeJumpFlashTarget.title === prog.title &&
    activeJumpFlashTarget.startMs === prog.start.getTime()
  );
}

const sourceMetaCache = new Map();
const windowProgramCache = new Map();
const singleChannelProgCache = new Map();
const inflightChunks = new Map();
const detachedWrapperCache = new Map();

function clearDetachedWrapperCache() {
  detachedWrapperCache.clear();
}

function getDetachedWrapperKey(sourceId, dateStr, channelId) {
  return `${sourceId}|${dateStr}|${virtualState.isHorizontal ? "H" : "V"}|${virtualState.minuteScale}|${state.currentMinuteHeight}|${channelId}`;
}

function formatTimeHHMM(date) {
  const h = date.getHours();
  const m = date.getMinutes();
  return `${h < 10 ? "0" : ""}${h}:${m < 10 ? "0" : ""}${m}`;
}

let gridSearchState = {
  query: "",
  matchedChannelIds: null,
  matchedTitleSet: null,
  firstHit: null,
};

let virtualState = {
  channels: [],
  channelIdxById: new Map(),
  canvasEl: null,
  mountedWrappers: new Map(),
  isHorizontal: false,
  minuteScale: 2,
  unitSize: 300,
  totalMinutes: 1440,
  dayStart: null,
  dayEnd: null,
  dayStartTs: 0,
  dayEndTs: 0,
  dateStr: "",
  lastStartIdx: -1,
  lastEndIdx: -1,
  lastRawStart: 0,
  lastRawEnd: 0,
  lastPinnedId: null,
  viewportExtent: 0,
  containerOffset: 0,
  pendingMountIds: [],
  pendingMountSet: new Set(),
  pendingPopulateIds: [],
  pendingPopulateSet: new Set(),
  mountFlushRafId: null,
  prewarmTimerId: null,
  prewarmIdleId: null,
  scrollRafId: null,
  scrollIdleTimer: null,
  isScrollingClassActive: false,
  scrollListenerAttached: false,
  resizeObserverAttached: false,
};

function cancelPendingMountFlush() {
  if (virtualState.mountFlushRafId !== null) {
    cancelAnimationFrame(virtualState.mountFlushRafId);
    virtualState.mountFlushRafId = null;
  }
  virtualState.pendingMountIds = [];
  virtualState.pendingMountSet.clear();
  virtualState.pendingPopulateIds = [];
  virtualState.pendingPopulateSet.clear();
}

function cancelDayPrewarm() {
  if (virtualState.prewarmTimerId !== null) {
    clearTimeout(virtualState.prewarmTimerId);
    virtualState.prewarmTimerId = null;
  }
  if (virtualState.prewarmIdleId !== null) {
    if (typeof cancelIdleCallback === "function") {
      cancelIdleCallback(virtualState.prewarmIdleId);
    } else {
      clearTimeout(virtualState.prewarmIdleId);
    }
    virtualState.prewarmIdleId = null;
  }
}

function syncVirtualViewportMetrics(viewport, channelsContainer) {
  if (!viewport || !channelsContainer) return;
  const isHorizontal = virtualState.isHorizontal;
  virtualState.containerOffset = isHorizontal
    ? channelsContainer.offsetTop || 0
    : channelsContainer.offsetLeft || 0;
  virtualState.viewportExtent = isHorizontal
    ? viewport.clientHeight || 600
    : viewport.clientWidth || 900;
}

function precomputeChannelSearchFields(channels) {
  for (const ch of channels || []) {
    ch._normName = SearchUtils ? SearchUtils.normalizeText(ch.name || "") : (ch.name || "").toLowerCase();
  }
}

function setLruEntry(map, key, value, maxEntries) {
  if (map.has(key)) {
    map.delete(key);
  } else if (map.size >= maxEntries) {
    const oldest = map.keys().next().value;
    map.delete(oldest);
  }
  map.set(key, value);
}

function getLruEntry(map, key) {
  if (!map.has(key)) return null;
  const val = map.get(key);
  map.delete(key);
  map.set(key, val);
  return val;
}

export function invalidateEpgSourceCache(sourceId = null) {
  cacheInvalidationGen += 1;
  cancelDayPrewarm();
  clearDetachedWrapperCache();
  invalidateMobileEpgCache(sourceId);
  if (!sourceId) {
    sourceMetaCache.clear();
    windowProgramCache.clear();
    singleChannelProgCache.clear();
    inflightChunks.clear();
    return;
  }

  sourceMetaCache.delete(sourceId);
  sourceMetaCache.delete("__ALL_FAVORITES__");

  const prefix = `${sourceId}|`;
  const favPrefix = "__ALL_FAVORITES__|";
  for (const key of Array.from(windowProgramCache.keys())) {
    if (key.startsWith(prefix) || key.startsWith(favPrefix)) {
      windowProgramCache.delete(key);
    }
  }
  for (const key of Array.from(singleChannelProgCache.keys())) {
    if (key.startsWith(prefix) || key.startsWith(favPrefix)) {
      singleChannelProgCache.delete(key);
    }
  }
  for (const key of Array.from(inflightChunks.keys())) {
    if (key.startsWith(prefix) || key.startsWith(favPrefix)) {
      inflightChunks.delete(key);
    }
  }
}

function applySourceMetaToState(metaEntry, dateStr) {
  const dayInfo = metaEntry.dayActiveMap.get(dateStr) || {
    activeChannelIds: new Set(),
    earliestActualStartTs: null,
  };
  state.epgData = {
    channels: [...metaEntry.rawChannels],
    rawChannels: [...metaEntry.rawChannels],
    programmes: [],
    dates: metaEntry.dates,
    activeChannelIds: dayInfo.activeChannelIds,
    earliestActualStartTs: dayInfo.earliestActualStartTs,
    timeOffset: metaEntry.timeOffset || 0,
  };
  applyActiveSortToEpgChannels();
}

export async function ensureDayActiveChannels(sourceId, dateStr) {
  if (!sourceId || !dateStr) return;
  const metaEntry = getLruEntry(sourceMetaCache, sourceId);
  if (metaEntry && metaEntry.dayActiveMap.has(dateStr)) {
    const info = metaEntry.dayActiveMap.get(dateStr);
    state.epgData.activeChannelIds = info.activeChannelIds;
    state.epgData.earliestActualStartTs = info.earliestActualStartTs;
    return;
  }

  const { dayStartTs, dayEndTs } = getLocalDayBoundsTs(dateStr);
  const res = await invoke("get_day_active_channels", {
    sourceId,
    dayStartTs,
    dayEndTs,
  });
  const info = {
    activeChannelIds: new Set(res?.activeChannelIds || []),
    earliestActualStartTs: res?.earliestActualStartTs ?? null,
  };
  if (metaEntry) {
    metaEntry.dayActiveMap.set(dateStr, info);
  }
  if (state.currentSourceId === sourceId && state.selectedDateStr === dateStr) {
    state.epgData.activeChannelIds = info.activeChannelIds;
    state.epgData.earliestActualStartTs = info.earliestActualStartTs;
  }
}

export async function fetchEPG(options = {}) {
  if (isAndroidSingleColumnMode()) {
    return fetchMobileEPG(options);
  }
  const gen = ++epgFetchGen;
  const requestedSourceId = state.currentSourceId;

  if (!requestedSourceId) {
    renderEmptySourcesState();
    return;
  }

  updateAllFavBtnState();

  const initialBounds = getLocalDayBoundsTs(
    options.targetDateStr || state.selectedDateStr || formatLocalDateStr(new Date()),
  );

  // Fast path: serve metadata from client-side LRU cache
  const cachedMeta = !options.forceReload
    ? getLruEntry(sourceMetaCache, requestedSourceId)
    : null;

  if (cachedMeta) {
    applySourceMetaToState(cachedMeta, initialBounds.dateStr);
    await Promise.all([
      updateHeaderSortDropdown(),
      prepareCalendarMatchesForEpg(),
    ]);
    if (gen !== epgFetchGen || state.currentSourceId !== requestedSourceId) {
      return;
    }
    setupDateSelector(options.targetDateStr || null);
    if (state.selectedDateStr) {
      await ensureDayActiveChannels(requestedSourceId, state.selectedDateStr);
      if (gen !== epgFetchGen || state.currentSourceId !== requestedSourceId) {
        return;
      }
    }
    document.getElementById("status").textContent = t("status_ready");
    renderEPG();
    if (!options.skipScrollToNow) {
      scrollToNow();
    }
    if (document.getElementById("settingsOverlay").classList.contains("active")) {
      renderChannelOrderList();
    }
    return;
  }

  document.getElementById("status").textContent = t("status_loading");
  try {
    let meta = await invoke("get_source_epg_meta", {
      sourceId: requestedSourceId,
      dayStartTs: initialBounds.dayStartTs,
      dayEndTs: initialBounds.dayEndTs,
      tzOffsetSecs: initialBounds.tzOffsetSecs,
    });
    if (gen !== epgFetchGen || state.currentSourceId !== requestedSourceId) {
      return;
    }

    if (requestedSourceId === "__ALL_FAVORITES__") {
      if (!meta.channels || meta.channels.length === 0) {
        state.epgData = {
          channels: [],
          rawChannels: [],
          programmes: [],
          dates: [],
          activeChannelIds: new Set(),
          earliestActualStartTs: null,
          timeOffset: 0,
        };
        document.getElementById("status").textContent = t("status_ready");
        await updateHeaderSortDropdown();
        renderEmptyFavoritesState();
        return;
      }
    } else if (!meta.channels || meta.channels.length === 0) {
      const ok = await downloadSource(requestedSourceId, { skipFetch: true });
      if (gen !== epgFetchGen || state.currentSourceId !== requestedSourceId) {
        return;
      }
      if (ok) {
        meta = await invoke("get_source_epg_meta", {
          sourceId: requestedSourceId,
          dayStartTs: initialBounds.dayStartTs,
          dayEndTs: initialBounds.dayEndTs,
          tzOffsetSecs: initialBounds.tzOffsetSecs,
        });
        if (gen !== epgFetchGen || state.currentSourceId !== requestedSourceId) {
          return;
        }
      }
    }

    const channels = meta.channels || [];
    precomputeChannelSearchFields(channels);

    const dayActiveMap = new Map();
    dayActiveMap.set(initialBounds.dateStr, {
      activeChannelIds: new Set(meta.activeChannelIds || []),
      earliestActualStartTs: meta.earliestActualStartTs ?? null,
    });

    const metaEntry = {
      rawChannels: [...channels],
      dates: meta.dates || [],
      timeOffset: meta.timeOffset || 0,
      dayActiveMap,
    };

    if (channels.length > 0) {
      setLruEntry(sourceMetaCache, requestedSourceId, metaEntry, MAX_CACHED_EPG_SOURCES);
    }

    applySourceMetaToState(metaEntry, initialBounds.dateStr);
    await Promise.all([
      updateHeaderSortDropdown(),
      prepareCalendarMatchesForEpg(),
    ]);
    if (gen !== epgFetchGen || state.currentSourceId !== requestedSourceId) {
      return;
    }

    setupDateSelector(options.targetDateStr || null);
    if (state.selectedDateStr && state.selectedDateStr !== initialBounds.dateStr) {
      await ensureDayActiveChannels(requestedSourceId, state.selectedDateStr);
      if (gen !== epgFetchGen || state.currentSourceId !== requestedSourceId) {
        return;
      }
    }

    document.getElementById("status").textContent = t("status_ready");
    renderEPG();
    if (!options.skipScrollToNow) {
      scrollToNow();
    }

    if (document.getElementById("settingsOverlay").classList.contains("active")) {
      renderChannelOrderList();
    }
  } catch (err) {
    if (gen !== epgFetchGen) return;
    console.error("fetchEPG failed:", err);
    const detail = typeof err === "string" ? err : err?.message || "";
    document.getElementById("status").textContent = detail
      ? `${t("status_error")} (${detail})`
      : t("status_error");
  }
}

function updateDateNavBtns() {
  const dateSelect = document.getElementById("dateSelect");
  const prevBtn = document.getElementById("prevDayBtn");
  const nextBtn = document.getElementById("nextDayBtn");
  if (!dateSelect) return;
  const count = dateSelect.options.length;
  const idx = dateSelect.selectedIndex;
  if (prevBtn) prevBtn.disabled = idx <= 0;
  if (nextBtn) nextBtn.disabled = idx < 0 || idx >= count - 1;
}

export async function navigateDate(delta) {
  const dateSelect = document.getElementById("dateSelect");
  if (!dateSelect || dateSelect.options.length === 0) return;
  const newIdx = dateSelect.selectedIndex + delta;
  if (newIdx >= 0 && newIdx < dateSelect.options.length) {
    dateSelect.selectedIndex = newIdx;
    state.selectedDateStr = dateSelect.value;
    updateDateNavBtns();
    if (isAndroid()) {
      syncMobileDateSelectFromDesktop();
    }
    await ensureDayActiveChannels(state.currentSourceId, state.selectedDateStr);
    renderEPG();
    const activeSearch = document.getElementById("searchInput")?.value.trim();
    if (activeSearch) {
      schedulePhase2GridSearch(activeSearch);
    }
  }
}

export function setupDateSelector(preferredDateStr = null) {
  const dateSelect = document.getElementById("dateSelect");
  if (!dateSelect) return;

  const sortedDates = Array.isArray(state.epgData.dates)
    ? [...state.epgData.dates].sort()
    : [];
  dateSelect.innerHTML = "";

  sortedDates.forEach((d) => {
    const opt = document.createElement("option");
    opt.value = d;
    opt.textContent = formatDateLabel(d);
    dateSelect.appendChild(opt);
  });

  const todayStr = formatLocalDateStr(new Date());
  if (preferredDateStr && sortedDates.includes(preferredDateStr)) {
    state.selectedDateStr = preferredDateStr;
  } else if (sortedDates.includes(todayStr)) {
    state.selectedDateStr = todayStr;
  } else if (sortedDates.length > 0) {
    state.selectedDateStr = sortedDates[0];
  } else {
    state.selectedDateStr = todayStr;
  }
  dateSelect.value = state.selectedDateStr;

  updateDateNavBtns();

  dateSelect.onchange = async (e) => {
    state.selectedDateStr = e.target.value;
    updateDateNavBtns();
    await ensureDayActiveChannels(state.currentSourceId, state.selectedDateStr);
    renderEPG();
    const activeSearch = document.getElementById("searchInput")?.value.trim();
    if (activeSearch) {
      schedulePhase2GridSearch(activeSearch);
    }
  };
}

function setupMainHeaderPointerDrag(headerItem, columnWrapper, channelId) {
  const isHorizontal = state.currentLayout === "horizontal";
  const itemSelector = isHorizontal
    ? ".channel-row-wrapper"
    : ".channel-column-wrapper";

  headerItem.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    if (
      e.target.closest(".channel-header-fav-btn") ||
      e.target.closest(".channel-header-rename-btn") ||
      e.target.closest(".channel-all-progs-badge")
    ) {
      return;
    }
    let isDraggingCol = false;
    const startX = e.clientX;
    const startY = e.clientY;
    let currentDragOverEl = null;
    let dragRafId = null;
    let latestMoveX = 0;
    let latestMoveY = 0;

    const updateDragTarget = () => {
      dragRafId = null;
      if (!isDraggingCol) return;
      const targetCol = document
        .elementFromPoint(latestMoveX, latestMoveY)
        ?.closest(itemSelector);
      const nextTarget =
        targetCol && targetCol.dataset.channelId !== channelId ? targetCol : null;
      if (currentDragOverEl && currentDragOverEl !== nextTarget) {
        currentDragOverEl.classList.remove("drag-over");
      }
      if (nextTarget && nextTarget !== currentDragOverEl) {
        nextTarget.classList.add("drag-over");
      }
      currentDragOverEl = nextTarget;
    };

    const onPointerMove = (moveEvent) => {
      latestMoveX = moveEvent.clientX;
      latestMoveY = moveEvent.clientY;
      const dist = Math.hypot(
        latestMoveX - startX,
        latestMoveY - startY,
      );
      if (!isDraggingCol && dist > 5) {
        isDraggingCol = true;
        pinnedDragChannelId = channelId;
        columnWrapper.classList.add("dragging");
        try {
          headerItem.setPointerCapture(e.pointerId);
        } catch (_err) {}
      }

      if (isDraggingCol && dragRafId === null) {
        dragRafId = requestAnimationFrame(updateDragTarget);
      }
    };

    const onPointerUp = async (upEvent) => {
      document.removeEventListener("pointermove", onPointerMove);
      document.removeEventListener("pointerup", onPointerUp);
      document.removeEventListener("pointercancel", onPointerUp);

      if (dragRafId !== null) {
        cancelAnimationFrame(dragRafId);
        dragRafId = null;
      }

      try {
        headerItem.releasePointerCapture(e.pointerId);
      } catch (_err) {}

      columnWrapper.classList.remove("dragging");
      if (currentDragOverEl) {
        currentDragOverEl.classList.remove("drag-over");
        currentDragOverEl = null;
      }

      const wasDragging = isDraggingCol;
      isDraggingCol = false;
      pinnedDragChannelId = null;

      if (!wasDragging) return;

      const targetCol = document
        .elementFromPoint(upEvent.clientX, upEvent.clientY)
        ?.closest(itemSelector);
      if (
        targetCol &&
        targetCol.dataset.channelId &&
        targetCol.dataset.channelId !== channelId
      ) {
        const targetId = targetCol.dataset.channelId;
        const fromIdx = state.epgData.channels.findIndex((c) => c.id === channelId);
        const toIdx = state.epgData.channels.findIndex((c) => c.id === targetId);

        if (fromIdx !== -1 && toIdx !== -1) {
          const [moved] = state.epgData.channels.splice(fromIdx, 1);
          state.epgData.channels.splice(toIdx, 0, moved);
          state.epgData.rawChannels = [...state.epgData.channels];
          const cachedMeta = sourceMetaCache.get(state.currentSourceId);
          if (cachedMeta) {
            cachedMeta.rawChannels = [...state.epgData.channels];
          }
          const newOrder = state.epgData.channels.map((c) => c.id);
          await invoke("save_channel_order", {
            sourceId: state.currentSourceId,
            order: newOrder,
          });
          renderEPG({ preserveScroll: true });
          if (
            document
              .getElementById("settingsOverlay")
              .classList.contains("active")
          ) {
            renderChannelOrderList();
          }
          return;
        }
      }
      updateVisibleChannels();
    };

    document.addEventListener("pointermove", onPointerMove);
    document.addEventListener("pointerup", onPointerUp);
    document.addEventListener("pointercancel", onPointerUp);
  });
}

function createProgrammeCardElement(prog, channel, opts) {
  if (!prog?.start || isNaN(prog.start.getTime()) || !prog?.stop || isNaN(prog.stop.getTime())) {
    return null;
  }
  const {
    dayStart,
    totalMinutes,
    isHorizontal,
    minuteScale,
    now,
    isHighlight,
  } = opts;

  const { startDiffMin, durationMin } = computeProgrammeSpanMinutes(
    prog.start,
    prog.stop,
    dayStart,
    totalMinutes,
  );
  if (durationMin <= 0) return null;

  const isFav = isProgrammeFavorite(prog.title, prog.favKey);
  const isTrakt = !!prog.isTraktWatchlist;
  const progSourceId = prog.sourceId || channel?.sourceId || state.currentSourceId;
  const progChannelId = channel?.id || prog.channel;
  const epgKey = buildCalendarEpgKey(progSourceId, progChannelId, prog.start);
  const isGoogleCal = isOnGoogleCalendar(epgKey);
  const isActual = prog.start <= now && prog.stop > now;
  const isJumpFlash = isJumpFlashTarget(progSourceId, progChannelId, prog);

  const progEl = document.createElement("div");
  progEl.className = `programme ${isFav ? "favorite" : ""} ${isTrakt ? "trakt-watchlist" : ""} ${isHighlight ? "highlight" : ""} ${isActual ? "actual" : ""} ${isJumpFlash ? "trakt-jump-flash" : ""}`;
  if (isHorizontal) {
    progEl.style.left = `${startDiffMin * minuteScale}px`;
    progEl.style.width = `${Math.max(20, durationMin * minuteScale - 1)}px`;
  } else {
    progEl.style.top = `${startDiffMin * state.currentMinuteHeight}px`;
    progEl.style.height = `${Math.max(16, durationMin * state.currentMinuteHeight - 1)}px`;
  }

  const startStr = prog._startStr || formatTimeHHMM(prog.start);
  const stopStr = prog._stopStr || formatTimeHHMM(prog.stop);

  progEl._progData = {
    prog,
    channel,
    progSourceId,
    progChannelId,
    epgKey,
    isFav,
    isTrakt,
    isGoogleCal,
    isHighlight,
    isActual,
    startStr,
    stopStr,
  };

  const cornerBadgesHtml =
    isGoogleCal || isTrakt
      ? `<div class="prog-corner-badges">${
          isGoogleCal
            ? `<span class="google-cal-epg-badge" title="${escapeHtml(t("google_calendar_epg_tooltip"))}">${getGoogleCalendarIconSvg(new Date().getDate(), 12)}</span>`
            : ""
        }${
          isTrakt
            ? `<span class="trakt-epg-badge" title="${escapeHtml(t("trakt_on_watchlist_tooltip"))}">${iconHtml("trakt-epg-badge", 12)}</span>`
            : ""
        }</div>`
      : "";

  progEl.innerHTML = `
    <div class="prog-header">
      <span class="start-badge">${startStr}</span>
      <span class="prog-title" title="${escapeHtml(prog.title)}">${escapeHtml(prog.title)}</span>
      <span class="fav-star ${isFav ? "active" : ""}"></span>
    </div>
    ${prog.desc ? `<div class="prog-desc">${escapeHtml(prog.desc)}</div>` : ""}
    ${cornerBadgesHtml}
  `;
  progEl.dataset.rendered = "true";

  return progEl;
}

function buildChannelHeaderElement(channel, isHorizontal) {
  const headerItem = document.createElement("div");
  headerItem.className = isHorizontal
    ? "channel-row-header"
    : "channel-header-item";
  headerItem.dataset.channelId = channel.id;

  const effectiveLogo = channel.cachedIcon || "";
  const showSourceBadge =
    state.currentSourceId === "__ALL_FAVORITES__" || !!channel.sourceName;
  const sourceBadgeText = channel.sourceName || channel.countryCode || "";
  const sourceBadgeHtml =
    showSourceBadge && sourceBadgeText
      ? `<span class="channel-source-badge" title="${escapeHtml(channel.sourceName || "")}">${escapeHtml(sourceBadgeText)}</span>`
      : "";

  const nameTextGroup = `<span>${escapeHtml(channel.name)}</span>`;

  headerItem.innerHTML = `
    <div class="channel-name-badge ${channel.isFavorite ? "favorite-channel" : ""}" title="${escapeHtml(channel.originalName || channel.name)}">
        ${nameTextGroup}
    </div>
    <div class="channel-header-btns-row">
        <button class="channel-header-rename-btn" title="${escapeHtml(t("channel_edit_title"))}">${iconHtml("dots", 16)}</button>
        <button class="channel-header-fav-btn ${channel.isFavorite ? "active" : ""}" title="${escapeHtml(channel.isFavorite ? t("channel_fav_toggle_on") : t("channel_fav_toggle_off"))}">${iconHtml(channel.isFavorite ? "star-filled" : "star", 18)}</button>
    </div>
    <button class="channel-all-progs-badge" title="${escapeHtml(t("all_programs_badge_title"))}">
        <span>${iconHtml("calendar", 12)} ${escapeHtml(t("all_programs_badge"))}</span>
    </button>
    <div class="channel-header-source-col">
        ${sourceBadgeHtml}
    </div>
  `;

  const nameBadge = headerItem.querySelector(".channel-name-badge");
  const mountChannelLogo = (src) => {
    if (!nameBadge || !src) return;
    nameBadge.querySelector(".channel-header-logo")?.remove();
    const img = appendSafeImage(nameBadge, src, {
      className: "channel-header-logo",
      prepend: true,
    });
    if (img && src.includes("epgimg.localhost")) {
      const origErr = img.onerror;
      img.onerror = () => {
        img.onerror = origErr;
        if (!channel._logoRetried) {
          channel._logoRetried = true;
          channel.cachedIcon = null;
          ensureChannelLogoCached(
            channel,
            (freshSrc) => {
              if (nameBadge.isConnected && freshSrc) {
                mountChannelLogo(freshSrc);
              }
            },
            { forceRetry: true },
          );
        } else {
          img.classList.add("u-hidden");
        }
      };
    }
  };

  if (effectiveLogo) {
    mountChannelLogo(effectiveLogo);
  } else {
    ensureChannelLogoCached(channel, (cachedSrc) => {
      if (nameBadge && nameBadge.isConnected && cachedSrc) {
        mountChannelLogo(cachedSrc);
      }
    });
  }

  const allProgsBtn = headerItem.querySelector(".channel-all-progs-badge");
  if (allProgsBtn) {
    allProgsBtn.onclick = (e) => {
      e.stopPropagation();
      state.activeSingleChannelId = channel.id;
      renderEPG();
      scrollToNow();
    };
  }

  const renameBtn = headerItem.querySelector(".channel-header-rename-btn");
  if (renameBtn) {
    renameBtn.onclick = async (e) => {
      e.stopPropagation();
      const result = await openChannelEditModal(channel);
      if (!result) return;

      const targetSrc = channel.sourceId || state.currentSourceId;
      const targetChId = channel.id.includes("::")
        ? channel.id.split("::").slice(1).join("::")
        : channel.id;

      if (result.action === "reset") {
        await invoke("rename_channel", {
          sourceId: targetSrc,
          channelId: targetChId,
          name: "",
        });
        channel.customName = null;
        channel.name = channel.originalName || channel.name;
      } else if (result.action === "save") {
        await invoke("rename_channel", {
          sourceId: targetSrc,
          channelId: targetChId,
          name: result.name,
        });
        const savedLogo =
          (await invoke("set_channel_logo", {
            sourceId: targetSrc,
            channelId: targetChId,
            logoUrl: result.logo,
          })) ?? result.logo;
        channel.customName = result.name || null;
        channel.name = result.name || channel.originalName || channel.name;
        channel.customIcon = savedLogo || null;
        channel.cachedIcon = null;
        channel.iconFailed = false;
        if (savedLogo) {
          invoke("cache_logo", { url: savedLogo })
            .then((dataUri) => {
              channel.cachedIcon = dataUri;
              channel.iconFailed = false;
              refreshMountedChannelHeader(channel);
            })
            .catch(() => {
              channel.iconFailed = true;
            });
        }
      }
      channel._normName = SearchUtils
        ? SearchUtils.normalizeText(channel.name || "")
        : (channel.name || "").toLowerCase();

      refreshMountedChannelHeader(channel);
      if (document.getElementById("settingsOverlay").classList.contains("active")) {
        renderChannelOrderList();
      }
    };
  }

  const favBtn = headerItem.querySelector(".channel-header-fav-btn");
  if (favBtn) {
    favBtn.onclick = async (e) => {
      e.stopPropagation();
      const targetSrc = channel.sourceId || state.currentSourceId;
      const targetChId = channel.id.includes("::")
        ? channel.id.split("::").slice(1).join("::")
        : channel.id;
      const newFav = await invoke("toggle_channel_favorite", {
        sourceId: targetSrc,
        channelId: targetChId,
      });
      channel.isFavorite = newFav;
      invalidateEpgSourceCache(targetSrc);
      if (state.currentSourceId === "__ALL_FAVORITES__" && !newFav) {
        state.epgData.channels = state.epgData.channels.filter(
          (c) => c.id !== channel.id,
        );
        state.epgData.rawChannels = [...state.epgData.channels];
        if (state.epgData.channels.length === 0) {
          renderEmptyFavoritesState();
          return;
        }
      } else {
        state.epgData.channels.sort((a, b) => {
          if (a.isFavorite !== b.isFavorite) {
            return a.isFavorite ? -1 : 1;
          }
          return 0;
        });
        state.epgData.rawChannels = [...state.epgData.channels];
      }
      renderEPG({ preserveScroll: true });
      if (document.getElementById("settingsOverlay").classList.contains("active")) {
        renderChannelOrderList();
      }
    };
  }

  return headerItem;
}

async function renderSingleChannelMultiDay(
  channel,
  filterText,
  isHorizontal,
  minuteScale,
  { preserveScroll = false, prevScrollLeft = null, prevScrollTop = null } = {},
) {
  const myEpoch = renderEpoch;
  const channelsContainer = document.getElementById("channelsContainer");
  channelsContainer.innerHTML = "";

  const cacheKey = `${state.currentSourceId}|${channel.id}`;
  let chAllProgs = getLruEntry(singleChannelProgCache, cacheKey);

  if (!chAllProgs) {
    const loadingDiv = document.createElement("div");
    loadingDiv.className = "empty-epg-message";
    loadingDiv.textContent = t("status_loading");
    channelsContainer.appendChild(loadingDiv);

    try {
      const rawList = await invoke("get_channel_programmes", {
        sourceId: state.currentSourceId,
        channelId: channel.id,
        dateStr: null,
      });
      if (myEpoch !== renderEpoch || state.activeSingleChannelId !== channel.id) {
        return;
      }
      const defaultOffset = state.epgData.timeOffset || 0;
      chAllProgs = (rawList || []).map((p) => {
        const offset =
          p.timeOffset !== undefined && p.timeOffset !== null
            ? p.timeOffset
            : defaultOffset;
        return {
          id: p.id ?? null,
          channel: p.channel,
          sourceId: p.sourceId || channel.sourceId || state.currentSourceId,
          startTs: p.startTs ?? null,
          stopTs: p.stopTs ?? null,
          start: parseEPGDate(p.start, offset),
          stop: parseEPGDate(p.stop || p.start, offset),
          title: p.title,
          desc: p.desc || "",
          descTruncated: !!p.descTruncated,
          favKey: p.favKey || null,
          isTraktWatchlist: !!p.isTraktWatchlist,
        };
      });
      setLruEntry(singleChannelProgCache, cacheKey, chAllProgs, MAX_SINGLE_CHANNEL_CACHE);
    } catch (err) {
      console.error(err);
      channelsContainer.innerHTML = "";
      return;
    }
  }

  if (myEpoch !== renderEpoch || state.activeSingleChannelId !== channel.id) {
    return;
  }

  channelsContainer.innerHTML = "";
  const byDate = new Map();
  for (const p of chAllProgs) {
    if (!p.start || isNaN(p.start.getTime())) continue;
    const key = formatLocalDateStr(p.start);
    if (!byDate.has(key)) byDate.set(key, []);
    byDate.get(key).push(p);

    const endValid = p.stop && !isNaN(p.stop.getTime()) && p.stop.getTime() > p.start.getTime();
    if (endValid) {
      const endKey = formatLocalDateStr(new Date(p.stop.getTime() - 1));
      if (endKey !== key) {
        if (!byDate.has(endKey)) byDate.set(endKey, []);
        byDate.get(endKey).push(p);
      }
    }
  }

  const sortedDates = Array.from(byDate.keys()).sort();
  const totalMinutes = 1440;
  const now = new Date();
  let firstMatchEl = null;

  const progQuery =
    filterText && SearchUtils ? SearchUtils.prepareQuery(filterText) : null;
  const channelQuery =
    filterText && SearchUtils
      ? SearchUtils.prepareQuery(filterText, { minFuzzyLength: 6 })
      : null;
  const chNameMatch = filterText
    ? channelQuery
      ? SearchUtils.matchPrepared(channel.name, channelQuery)
      : fuzzySearchMatch(channel.name, filterText, { minFuzzyLength: 6 })
    : false;
  const progMatchCache = filterText ? new Map() : null;
  const isProgMatch = (title) => {
    if (!filterText) return false;
    const key = title || "";
    let hit = progMatchCache.get(key);
    if (hit === undefined) {
      hit = progQuery
        ? SearchUtils.matchPrepared(key, progQuery)
        : fuzzySearchMatch(key, filterText);
      progMatchCache.set(key, hit);
    }
    return hit;
  };

  const frag = document.createDocumentFragment();
  sortedDates.forEach((dateStr) => {
    const dayStart = new Date(`${dateStr}T00:00:00`);
    const dayEnd = new Date(dayStart);
    dayEnd.setDate(dayEnd.getDate() + 1);

    const dayProgs = byDate.get(dateStr) || [];
    if (filterText) {
      if (!chNameMatch && !dayProgs.some((p) => isProgMatch(p.title))) return;
    }

    const wrapper = document.createElement("div");
    wrapper.className = isHorizontal
      ? "channel-row-wrapper day-row-wrapper"
      : "channel-column-wrapper day-column-wrapper";
    wrapper.dataset.dateStr = dateStr;

    const headerItem = document.createElement("div");
    headerItem.className = isHorizontal
      ? "channel-row-header day-row-header"
      : "channel-header-item day-column-header";
    headerItem.dataset.dateStr = dateStr;

    const { fullDateStr, dayLabel, isToday } = formatDayHeader(dateStr);
    headerItem.innerHTML = `
      <div class="channel-name-badge day-header-badge ${isToday ? "today-badge" : ""}">
        <div class="day-badge-date">${fullDateStr}</div>
        <div class="day-badge-name">${dayLabel}</div>
      </div>
    `;
    wrapper.appendChild(headerItem);

    const grid = document.createElement("div");
    grid.className = isHorizontal ? "channel-row-programmes" : "programme-grid";

    dayProgs.forEach((prog) => {
      const isHighlight = filterText ? isProgMatch(prog.title) : false;
      const progEl = createProgrammeCardElement(prog, channel, {
        dayStart,
        dayEnd,
        totalMinutes,
        isHorizontal,
        minuteScale,
        now,
        isHighlight,
      });
      if (!progEl) return;
      if (isHighlight && !firstMatchEl) {
        firstMatchEl = progEl;
      }
      grid.appendChild(progEl);
    });

    wrapper.appendChild(grid);
    frag.appendChild(wrapper);
  });

  channelsContainer.appendChild(frag);
  renderNowLine();

  if (firstMatchEl) {
    const viewport = document.getElementById("epgViewport");
    if (isHorizontal) {
      viewport.scrollLeft = Math.max(0, firstMatchEl.offsetLeft - 350);
    } else {
      viewport.scrollTop = Math.max(0, firstMatchEl.offsetTop - 150);
    }
  } else if (preserveScroll) {
    const viewport = document.getElementById("epgViewport");
    if (viewport) {
      if (prevScrollLeft !== null && prevScrollLeft !== undefined) {
        viewport.scrollLeft = prevScrollLeft;
      }
      if (prevScrollTop !== null && prevScrollTop !== undefined) {
        viewport.scrollTop = prevScrollTop;
      }
    }
  } else {
    scrollToNow();
  }
}

function getWindowCacheKey(sourceId, dateStr, channelId) {
  return `${sourceId}|${dateStr}|${channelId}`;
}

function populateChannelGridTrack(grid, channel, progs, wrapper = null) {
  if (!progs || progs.length === 0) {
    grid.innerHTML = "";
    if (wrapper) wrapper._hasPopulatedProgs = true;
    return;
  }
  const nowMs = Date.now();
  const todayDayNum = new Date(nowMs).getDate();
  const matchedTitles =
    gridSearchState.query && gridSearchState.matchedTitleSet
      ? gridSearchState.matchedTitleSet
      : null;

  const dayStart = virtualState.dayStart;
  const totalMinutes = virtualState.totalMinutes;
  const isHorizontal = virtualState.isHorizontal;
  const minuteScale = virtualState.minuteScale;
  const minuteHeight = state.currentMinuteHeight;
  const fallbackSourceId = channel?.sourceId || state.currentSourceId;
  const fallbackChannelId = channel?.id;

  let traktBadgeIcon = null;
  let traktTooltipEsc = null;
  let gcalIcon = null;
  let gcalTooltipEsc = null;

  const htmlParts = [];
  const metaList = [];

  for (let i = 0; i < progs.length; i++) {
    const prog = progs[i];
    if (!prog?.start || !prog?.stop) continue;
    const startMs = prog.start.getTime();
    const stopMs = prog.stop.getTime();
    if (Number.isNaN(startMs) || Number.isNaN(stopMs)) continue;

    const { startDiffMin, durationMin } = computeProgrammeSpanMinutes(
      prog.start,
      prog.stop,
      dayStart,
      totalMinutes,
    );
    if (durationMin <= 0) continue;

    const isFav = isProgrammeFavorite(prog.title, prog.favKey);
    const isTrakt = !!prog.isTraktWatchlist;
    const progSourceId = prog.sourceId || fallbackSourceId;
    const progChannelId = fallbackChannelId || prog.channel;
    const epgKey = buildCalendarEpgKey(progSourceId, progChannelId, prog.start);
    const isGoogleCal = isOnGoogleCalendar(epgKey);
    const isActual = startMs <= nowMs && stopMs > nowMs;
    const isHighlight = matchedTitles ? matchedTitles.has(prog.title) : false;
    const isJumpFlash = isJumpFlashTarget(progSourceId, progChannelId, prog);
    const startStr = prog._startStr || formatTimeHHMM(prog.start);
    const stopStr = prog._stopStr || formatTimeHHMM(prog.stop);

    const styleAttr = isHorizontal
      ? `left:${startDiffMin * minuteScale}px;width:${Math.max(20, durationMin * minuteScale - 1)}px`
      : `top:${startDiffMin * minuteHeight}px;height:${Math.max(16, durationMin * minuteHeight - 1)}px`;

    let cls = "programme";
    if (isFav) cls += " favorite";
    if (isTrakt) cls += " trakt-watchlist";
    if (isHighlight) cls += " highlight";
    if (isActual) cls += " actual";
    if (isJumpFlash) cls += " trakt-jump-flash";

    let cornerBadgesHtml = "";
    if (isGoogleCal || isTrakt) {
      let inner = "";
      if (isGoogleCal) {
        if (gcalIcon === null) {
          gcalIcon = getGoogleCalendarIconSvg(todayDayNum, 12);
          gcalTooltipEsc = escapeHtml(t("google_calendar_epg_tooltip"));
        }
        inner += `<span class="google-cal-epg-badge" title="${gcalTooltipEsc}">${gcalIcon}</span>`;
      }
      if (isTrakt) {
        if (traktBadgeIcon === null) {
          traktBadgeIcon = iconHtml("trakt-epg-badge", 12);
          traktTooltipEsc = escapeHtml(t("trakt_on_watchlist_tooltip"));
        }
        inner += `<span class="trakt-epg-badge" title="${traktTooltipEsc}">${traktBadgeIcon}</span>`;
      }
      cornerBadgesHtml = `<div class="prog-corner-badges">${inner}</div>`;
    }

    const escTitle = escapeHtml(prog.title);
    const descHtml = prog.desc ? `<div class="prog-desc">${escapeHtml(prog.desc)}</div>` : "";

    htmlParts.push(
      `<div class="${cls}" style="${styleAttr}" data-rendered="true"><div class="prog-header"><span class="start-badge">${startStr}</span><span class="prog-title" title="${escTitle}">${escTitle}</span><span class="fav-star${isFav ? " active" : ""}"></span></div>${descHtml}${cornerBadgesHtml}</div>`,
    );

    metaList.push({
      prog,
      channel,
      progSourceId,
      progChannelId,
      epgKey,
      isFav,
      isTrakt,
      isGoogleCal,
      isHighlight,
      isActual,
      startStr,
      stopStr,
    });
  }

  grid.innerHTML = htmlParts.join("");
  const children = grid.children;
  for (let i = 0; i < metaList.length && i < children.length; i++) {
    children[i]._progData = metaList[i];
  }
  if (wrapper) wrapper._hasPopulatedProgs = true;
}

function buildChannelWrapperElement(channel, idx, cachedProgs, missingIds) {
  const isHorizontal = virtualState.isHorizontal;
  const unitSize = virtualState.unitSize;
  const sourceId = state.currentSourceId;
  const dateStr = virtualState.dateStr;

  const detachedKey = getDetachedWrapperKey(sourceId, dateStr, channel.id);
  const detached = detachedWrapperCache.get(detachedKey);
  if (detached) {
    detachedWrapperCache.delete(detachedKey);
    if (detached._vIdx !== idx) {
      detached._vIdx = idx;
      if (isHorizontal) {
        detached.style.top = `${idx * unitSize}px`;
      } else {
        detached.style.left = `${idx * unitSize}px`;
      }
    }
    return detached;
  }

  const wrapper = document.createElement("div");
  wrapper.className = isHorizontal
    ? "channel-row-wrapper virtual-row"
    : "channel-column-wrapper virtual-col";
  wrapper.dataset.channelId = channel.id;
  wrapper._vIdx = idx;
  if (isHorizontal) {
    wrapper.style.top = `${idx * unitSize}px`;
    wrapper.style.height = `${unitSize}px`;
  } else {
    wrapper.style.left = `${idx * unitSize}px`;
    wrapper.style.width = `${unitSize}px`;
  }

  const headerItem = buildChannelHeaderElement(channel, isHorizontal);
  setupMainHeaderPointerDrag(headerItem, wrapper, channel.id);
  wrapper.appendChild(headerItem);

  const grid = document.createElement("div");
  grid.className = isHorizontal ? "channel-row-programmes" : "programme-grid";
  wrapper._gridEl = grid;
  wrapper._hasPopulatedProgs = false;
  if (cachedProgs) {
    populateChannelGridTrack(grid, channel, cachedProgs, wrapper);
  } else {
    grid.innerHTML = '<div class="channel-loading-skeleton"></div>';
    if (missingIds) missingIds.push(channel.id);
  }
  wrapper.appendChild(grid);
  return wrapper;
}

function scheduleMountFlush(epoch) {
  if (virtualState.mountFlushRafId !== null) return;
  virtualState.mountFlushRafId = requestAnimationFrame(() => {
    virtualState.mountFlushRafId = null;
    flushPendingMounts(epoch);
  });
}

function flushPendingMounts(epoch) {
  if (
    epoch !== renderEpoch ||
    state.activeSingleChannelId ||
    !virtualState.canvasEl
  ) {
    cancelPendingMountFlush();
    return;
  }

  const sourceId = state.currentSourceId;
  const dateStr = virtualState.dateStr;
  const frameStart = performance.now();
  const frag = document.createDocumentFragment();
  const missingIds = [];
  let workDone = 0;

  // 1. Populate mounted skeleton wrappers whose data arrived
  while (virtualState.pendingPopulateIds.length > 0) {
    if (workDone > 0 && performance.now() - frameStart >= MOUNT_FRAME_BUDGET_MS) {
      break;
    }
    const cid = virtualState.pendingPopulateIds.shift();
    virtualState.pendingPopulateSet.delete(cid);
    const wrapper = virtualState.mountedWrappers.get(cid);
    if (!wrapper || !wrapper.isConnected || wrapper._hasPopulatedProgs) continue;
    const cacheKey = getWindowCacheKey(sourceId, dateStr, cid);
    const progs = getLruEntry(windowProgramCache, cacheKey);
    if (!progs) continue;
    const idx = virtualState.channelIdxById.get(cid);
    const ch = idx !== undefined ? virtualState.channels[idx] : null;
    const grid =
      wrapper._gridEl ||
      wrapper.querySelector(
        virtualState.isHorizontal ? ".channel-row-programmes" : ".programme-grid",
      );
    if (grid && ch) {
      populateChannelGridTrack(grid, ch, progs, wrapper);
      workDone++;
    }
  }

  // 2. Mount pending wrappers (visible channels prioritized before overscan)
  while (virtualState.pendingMountIds.length > 0) {
    if (workDone > 0 && performance.now() - frameStart >= MOUNT_FRAME_BUDGET_MS) {
      break;
    }
    const entry = virtualState.pendingMountIds.shift();
    virtualState.pendingMountSet.delete(entry.channelId);
    if (virtualState.mountedWrappers.has(entry.channelId)) continue;
    const idx = virtualState.channelIdxById.get(entry.channelId);
    if (idx === undefined) continue;
    if (
      idx < virtualState.lastStartIdx ||
      idx > virtualState.lastEndIdx
    ) {
      if (entry.channelId !== pinnedDragChannelId) continue;
    }
    const channel = virtualState.channels[idx];
    if (!channel) continue;
    const cacheKey = getWindowCacheKey(sourceId, dateStr, channel.id);
    const cachedProgs = getLruEntry(windowProgramCache, cacheKey);
    const wrapper = buildChannelWrapperElement(channel, idx, cachedProgs, missingIds);
    virtualState.mountedWrappers.set(channel.id, wrapper);
    frag.appendChild(wrapper);
    workDone++;
  }

  if (frag.childNodes.length > 0) {
    virtualState.canvasEl.appendChild(frag);
  }

  if (missingIds.length > 0) {
    const dedupIds = Array.from(new Set(missingIds));
    fetchWindowBatch(dedupIds, epoch).catch((err) =>
      console.error("[EPG] window batch error:", err),
    );
  }

  if (
    virtualState.pendingMountIds.length > 0 ||
    virtualState.pendingPopulateIds.length > 0
  ) {
    scheduleMountFlush(epoch);
  }
}

async function fetchWindowBatch(channelIds, epoch, options = {}) {
  if (!channelIds || channelIds.length === 0) return;
  const sourceId = state.currentSourceId;
  const dateStr = virtualState.dateStr;
  const { dayStartTs, dayEndTs } = virtualState;
  const dataOnly = !!options.dataOnly;
  const syncPopulate = !!options.syncPopulate;

  const batches = [];
  for (let i = 0; i < channelIds.length; i += CHUNK_SIZE) {
    batches.push(channelIds.slice(i, i + CHUNK_SIZE));
  }

  await Promise.all(
    batches.map(async (batchIds) => {
      const toFetch = [];
      const waitPromises = [];
      for (const chId of batchIds) {
        const key = getWindowCacheKey(sourceId, dateStr, chId);
        if (windowProgramCache.has(key)) continue;
        if (inflightChunks.has(key)) {
          waitPromises.push(inflightChunks.get(key));
        } else {
          toFetch.push(chId);
        }
      }

      if (toFetch.length > 0) {
        const myCacheGen = cacheInvalidationGen;
        const fetchPromise = (async () => {
          try {
            const rows = await invoke("get_epg_window", {
              sourceId,
              channelIds: toFetch,
              windowStartTs: dayStartTs,
              windowEndTs: dayEndTs,
            });
            const grouped = new Map();
            for (const cid of toFetch) grouped.set(cid, []);
            for (const r of rows || []) {
              const list = grouped.get(r.channelId);
              if (list) {
                const startDate = new Date(r.startTs * 1000);
                const stopDate = new Date(r.stopTs * 1000);
                list.push({
                  id: r.id,
                  channel: r.channelId,
                  sourceId: r.sourceId,
                  startTs: r.startTs,
                  stopTs: r.stopTs,
                  start: startDate,
                  stop: stopDate,
                  _startStr: formatTimeHHMM(startDate),
                  _stopStr: formatTimeHHMM(stopDate),
                  title: r.title,
                  desc: r.desc || "",
                  descTruncated: !!r.descTruncated,
                  favKey: r.favKey || null,
                  isTraktWatchlist: !!r.isTraktWatchlist,
                });
              }
            }
            if (myCacheGen === cacheInvalidationGen) {
              for (const [cid, list] of grouped.entries()) {
                const k = getWindowCacheKey(sourceId, dateStr, cid);
                setLruEntry(windowProgramCache, k, list, MAX_WINDOW_CACHE_ENTRIES);
              }
            }
          } catch (err) {
            console.error("[EPG] get_epg_window error:", err);
          } finally {
            for (const cid of toFetch) {
              inflightChunks.delete(getWindowCacheKey(sourceId, dateStr, cid));
            }
          }
        })();

        for (const cid of toFetch) {
          inflightChunks.set(getWindowCacheKey(sourceId, dateStr, cid), fetchPromise);
        }
        waitPromises.push(fetchPromise);
      }

      if (waitPromises.length > 0) {
        await Promise.all(waitPromises);
      }

      if (
        dataOnly ||
        epoch !== renderEpoch ||
        state.currentSourceId !== sourceId ||
        virtualState.dateStr !== dateStr
      ) {
        return;
      }

      if (syncPopulate) {
        for (const cid of batchIds) {
          const wrapper = virtualState.mountedWrappers.get(cid);
          if (!wrapper || !wrapper.isConnected || wrapper._hasPopulatedProgs) continue;
          const cacheKey = getWindowCacheKey(sourceId, dateStr, cid);
          const progs = getLruEntry(windowProgramCache, cacheKey);
          if (!progs) continue;
          const ch = virtualState.channels[virtualState.channelIdxById.get(cid)];
          const grid =
            wrapper._gridEl ||
            wrapper.querySelector(
              virtualState.isHorizontal ? ".channel-row-programmes" : ".programme-grid",
            );
          if (grid && ch) {
            populateChannelGridTrack(grid, ch, progs, wrapper);
          }
        }
        return;
      }

      let queuedAny = false;
      const visibleFirst = [];
      const overscanLater = [];
      for (const cid of batchIds) {
        const wrapper = virtualState.mountedWrappers.get(cid);
        if (!wrapper || !wrapper.isConnected || wrapper._hasPopulatedProgs) continue;
        if (virtualState.pendingPopulateSet.has(cid)) continue;
        const idx = virtualState.channelIdxById.get(cid);
        if (idx === undefined) continue;
        virtualState.pendingPopulateSet.add(cid);
        if (idx >= virtualState.lastRawStart && idx <= virtualState.lastRawEnd) {
          visibleFirst.push(cid);
        } else {
          overscanLater.push(cid);
        }
        queuedAny = true;
      }
      if (queuedAny) {
        if (visibleFirst.length > 0) {
          virtualState.pendingPopulateIds.unshift(...visibleFirst);
        }
        if (overscanLater.length > 0) {
          virtualState.pendingPopulateIds.push(...overscanLater);
        }
        scheduleMountFlush(epoch);
      }
    }),
  );
}

function scheduleDayPrewarm(epoch) {
  cancelDayPrewarm();
  if (isAndroid() || state.activeSingleChannelId || gridSearchState.query) return;
  const total = virtualState.channels.length;
  if (total <= 0) return;

  const sourceId = state.currentSourceId;
  const dateStr = virtualState.dateStr;
  const myCacheGen = cacheInvalidationGen;

  // Build outward channel list capped at MAX_PREWARM_CHANNELS
  const limit = Math.min(total, MAX_PREWARM_CHANNELS);
  let cursor = 0;

  const scheduleNextIdle = () => {
    if (
      epoch !== renderEpoch ||
      myCacheGen !== cacheInvalidationGen ||
      state.currentSourceId !== sourceId ||
      virtualState.dateStr !== dateStr ||
      state.activeSingleChannelId
    ) {
      return;
    }

    const runStep = async () => {
      virtualState.prewarmIdleId = null;
      if (
        epoch !== renderEpoch ||
        myCacheGen !== cacheInvalidationGen ||
        state.currentSourceId !== sourceId ||
        virtualState.dateStr !== dateStr ||
        state.activeSingleChannelId
      ) {
        return;
      }
      // Pause pre-warming while user is actively scrolling
      if (virtualState.isScrollingClassActive) {
        virtualState.prewarmTimerId = setTimeout(() => {
          virtualState.prewarmTimerId = null;
          scheduleNextIdle();
        }, SCROLL_IDLE_MS + 80);
        return;
      }

      const batch = [];
      while (cursor < limit && batch.length < CHUNK_SIZE) {
        const ch = virtualState.channels[cursor++];
        if (!ch) continue;
        const k = getWindowCacheKey(sourceId, dateStr, ch.id);
        if (!windowProgramCache.has(k) && !inflightChunks.has(k)) {
          batch.push(ch.id);
        }
      }

      if (batch.length > 0) {
        try {
          await fetchWindowBatch(batch, epoch, { dataOnly: true });
        } catch (_err) {}
      }

      if (cursor < limit) {
        scheduleNextIdle();
      }
    };

    if (typeof requestIdleCallback === "function") {
      virtualState.prewarmIdleId = requestIdleCallback(runStep, { timeout: 500 });
    } else {
      virtualState.prewarmIdleId = setTimeout(runStep, 80);
    }
  };

  virtualState.prewarmTimerId = setTimeout(() => {
    virtualState.prewarmTimerId = null;
    scheduleNextIdle();
  }, PREWARM_INITIAL_DELAY_MS);
}

async function updateVisibleChannels(options = {}) {
  if (state.activeSingleChannelId || !virtualState.canvasEl) return;
  const viewport = document.getElementById("epgViewport");
  const channelsContainer = document.getElementById("channelsContainer");
  if (!viewport || !channelsContainer) return;

  const total = virtualState.channels.length;
  if (total === 0) return;

  const isHorizontal = virtualState.isHorizontal;
  const unitSize = virtualState.unitSize;
  if (virtualState.viewportExtent <= 0) {
    syncVirtualViewportMetrics(viewport, channelsContainer);
  }
  const viewOffset = isHorizontal
    ? Math.max(0, viewport.scrollTop - virtualState.containerOffset)
    : Math.max(0, viewport.scrollLeft - virtualState.containerOffset);
  const viewExtent = virtualState.viewportExtent || (isHorizontal ? 600 : 900);

  const rawStart = Math.max(0, Math.floor(viewOffset / unitSize));
  const rawEnd = Math.min(total - 1, Math.floor((viewOffset + viewExtent) / unitSize));
  const startIdx = Math.max(0, rawStart - OVERSCAN);
  const endIdx = Math.min(total - 1, rawEnd + OVERSCAN);
  const unmountStart = Math.max(0, rawStart - UNMOUNT_MARGIN);
  const unmountEnd = Math.min(total - 1, rawEnd + UNMOUNT_MARGIN);

  if (
    !options.force &&
    !options.awaitFetch &&
    startIdx === virtualState.lastStartIdx &&
    endIdx === virtualState.lastEndIdx &&
    pinnedDragChannelId === virtualState.lastPinnedId
  ) {
    return;
  }

  const delta = rawStart - virtualState.lastRawStart;
  virtualState.lastRawStart = rawStart;
  virtualState.lastRawEnd = rawEnd;
  virtualState.lastStartIdx = startIdx;
  virtualState.lastEndIdx = endIdx;
  virtualState.lastPinnedId = pinnedDragChannelId;

  const sourceId = state.currentSourceId;
  const dateStr = virtualState.dateStr;
  const pinnedIdx =
    pinnedDragChannelId && virtualState.channelIdxById.has(pinnedDragChannelId)
      ? virtualState.channelIdxById.get(pinnedDragChannelId)
      : -1;

  // Hysteresis unmount: keep wrappers inside [unmountStart..unmountEnd] to avoid DOM churn on back-and-forth scroll
  for (const [chId, wrapper] of virtualState.mountedWrappers.entries()) {
    const idx = virtualState.channelIdxById.get(chId);
    const keep =
      idx !== undefined &&
      ((idx >= unmountStart && idx <= unmountEnd) || idx === pinnedIdx);
    if (!keep) {
      wrapper.remove();
      virtualState.mountedWrappers.delete(chId);
      if (
        wrapper._hasPopulatedProgs &&
        !wrapper.classList.contains("dragging") &&
        idx !== undefined
      ) {
        const dKey = getDetachedWrapperKey(sourceId, dateStr, chId);
        setLruEntry(detachedWrapperCache, dKey, wrapper, MAX_DETACHED_WRAPPER_CACHE);
      }
    }
  }

  const missingIds = [];
  const frag = document.createDocumentFragment();
  const visibleToBuild = [];
  const overscanToBuild = [];
  const syncAll = !!options.awaitFetch;
  const syncVisible = !!options.syncVisible;
  const centerIdx = (rawStart + rawEnd) * 0.5;

  const visitIndex = (idx) => {
    const channel = virtualState.channels[idx];
    if (!channel) return;
    const cacheKey = getWindowCacheKey(sourceId, dateStr, channel.id);
    const cachedProgs = getLruEntry(windowProgramCache, cacheKey);
    const existing = virtualState.mountedWrappers.get(channel.id);

    if (existing) {
      if (existing._vIdx !== idx) {
        existing._vIdx = idx;
        if (isHorizontal) {
          existing.style.top = `${idx * unitSize}px`;
        } else {
          existing.style.left = `${idx * unitSize}px`;
        }
      }
      if (!cachedProgs && !existing._hasPopulatedProgs) {
        missingIds.push(channel.id);
      }
      return;
    }

    // Fast path: re-attach recently detached wrapper without rebuilding DOM
    const dKey = getDetachedWrapperKey(sourceId, dateStr, channel.id);
    if (detachedWrapperCache.has(dKey)) {
      const reused = buildChannelWrapperElement(channel, idx, cachedProgs, missingIds);
      virtualState.mountedWrappers.set(channel.id, reused);
      frag.appendChild(reused);
      return;
    }

    if (!cachedProgs) {
      missingIds.push(channel.id);
    }

    const isVis = (idx >= rawStart && idx <= rawEnd) || idx === pinnedIdx;
    const item = { idx, channel, cachedProgs, isVisible: isVis };
    if (isVis) {
      visibleToBuild.push(item);
    } else {
      overscanToBuild.push(item);
    }
  };

  for (let idx = startIdx; idx <= endIdx; idx++) {
    visitIndex(idx);
  }
  if (pinnedIdx !== -1 && (pinnedIdx < startIdx || pinnedIdx > endIdx)) {
    visitIndex(pinnedIdx);
  }

  // Prioritize closest to viewport center first
  visibleToBuild.sort((a, b) => Math.abs(a.idx - centerIdx) - Math.abs(b.idx - centerIdx));
  overscanToBuild.sort((a, b) => Math.abs(a.idx - centerIdx) - Math.abs(b.idx - centerIdx));

  // Reset stale pending mounts outside the new [startIdx..endIdx]
  virtualState.pendingMountIds = [];
  virtualState.pendingMountSet.clear();

  const frameStart = performance.now();
  let builtThisFrame = 0;

  const mountOrDefer = (list, mustBuildSync) => {
    for (let i = 0; i < list.length; i++) {
      const item = list[i];
      const withinBudget =
        mustBuildSync ||
        builtThisFrame === 0 ||
        performance.now() - frameStart < MOUNT_FRAME_BUDGET_MS;
      if (withinBudget) {
        const wrapper = buildChannelWrapperElement(
          item.channel,
          item.idx,
          item.cachedProgs,
          null,
        );
        virtualState.mountedWrappers.set(item.channel.id, wrapper);
        frag.appendChild(wrapper);
        builtThisFrame++;
      } else {
        if (!virtualState.pendingMountSet.has(item.channel.id)) {
          virtualState.pendingMountSet.add(item.channel.id);
          virtualState.pendingMountIds.push({
            idx: item.idx,
            channelId: item.channel.id,
            isVisible: item.isVisible,
          });
        }
      }
    }
  };

  mountOrDefer(visibleToBuild, syncAll || syncVisible);
  mountOrDefer(overscanToBuild, syncAll);

  if (frag.childNodes.length > 0) {
    virtualState.canvasEl.appendChild(frag);
  }

  if (virtualState.pendingMountIds.length > 0) {
    scheduleMountFlush(renderEpoch);
  }

  // Directional prefetch of up to 1 chunk ahead
  if (delta >= 0 && endIdx + 1 < total) {
    const pfEnd = Math.min(total - 1, endIdx + CHUNK_SIZE);
    for (let i = endIdx + 1; i <= pfEnd; i++) {
      const ch = virtualState.channels[i];
      const k = getWindowCacheKey(sourceId, dateStr, ch.id);
      if (!windowProgramCache.has(k) && !inflightChunks.has(k)) {
        missingIds.push(ch.id);
      }
    }
  } else if (delta < 0 && startIdx > 0) {
    const pfStart = Math.max(0, startIdx - CHUNK_SIZE);
    for (let i = pfStart; i < startIdx; i++) {
      const ch = virtualState.channels[i];
      const k = getWindowCacheKey(sourceId, dateStr, ch.id);
      if (!windowProgramCache.has(k) && !inflightChunks.has(k)) {
        missingIds.push(ch.id);
      }
    }
  }

  if (missingIds.length > 0) {
    const dedupIds = Array.from(new Set(missingIds));
    const p = fetchWindowBatch(dedupIds, renderEpoch, {
      syncPopulate: syncAll,
    }).catch((err) => console.error("[EPG] window batch error:", err));
    if (options.awaitFetch) {
      await p;
    }
  }
}

function refreshMountedProgramHighlights() {
  clearDetachedWrapperCache();
  const matchedTitles =
    gridSearchState.query && gridSearchState.matchedTitleSet
      ? gridSearchState.matchedTitleSet
      : null;
  for (const wrapper of virtualState.mountedWrappers.values()) {
    const progs = wrapper.querySelectorAll(".programme");
    for (const el of progs) {
      const title = el._progData?.prog?.title || "";
      const hit = matchedTitles ? matchedTitles.has(title) : false;
      el.classList.toggle("highlight", hit);
    }
  }
}

function getFilteredVisibleChannels(filterText) {
  const channels = state.epgData.channels || [];
  const activeIds = state.epgData.activeChannelIds;
  const hasActiveFilter = activeIds instanceof Set;

  let channelQuery = null;
  if (filterText && SearchUtils) {
    channelQuery = SearchUtils.prepareQuery(filterText, { minFuzzyLength: 6 });
  }
  const progMatchedIds =
    filterText &&
    gridSearchState.query.toLowerCase() === filterText &&
    gridSearchState.matchedChannelIds
      ? gridSearchState.matchedChannelIds
      : null;

  const result = [];
  for (const ch of channels) {
    if (ch.isHidden) continue;
    if (hasActiveFilter && !activeIds.has(ch.id)) continue;

    if (filterText) {
      const chNameMatch = channelQuery
        ? SearchUtils.matchPrepared(ch._normName || ch.name || "", channelQuery)
        : fuzzySearchMatch(ch.name || "", filterText, { minFuzzyLength: 6 });
      const progMatch = progMatchedIds ? progMatchedIds.has(ch.id) : false;
      if (!chNameMatch && !progMatch) continue;
    }
    result.push(ch);
  }
  return result;
}

export function renderEPG(options = {}) {
  if (isAndroidSingleColumnMode()) {
    renderMobileEPG();
    return;
  }
  if (!state.currentSourceId || state.sources.length === 0) {
    renderEmptySourcesState();
    return;
  }

  renderEpoch += 1;
  cancelPendingMountFlush();
  cancelDayPrewarm();
  clearDetachedWrapperCache();
  const viewport = document.getElementById("epgViewport");
  const prevScrollLeft = options.preserveScroll && viewport ? viewport.scrollLeft : null;
  const prevScrollTop = options.preserveScroll && viewport ? viewport.scrollTop : null;

  const rootStyleBefore = getComputedStyle(document.documentElement);
  const channelColWidth =
    parseInt(rootStyleBefore.getPropertyValue("--channel-col-width"), 10) || 300;
  const channelRowHeight =
    parseInt(rootStyleBefore.getPropertyValue("--channel-row-height"), 10) || 80;
  const headerHeight =
    parseInt(rootStyleBefore.getPropertyValue("--header-height"), 10) || 80;

  const filterText = (document.getElementById("searchInput")?.value || "")
    .toLowerCase()
    .trim();
  const epgGridEl = document.getElementById("epgGrid");
  const timeColumn = document.getElementById("timeColumn");
  const channelsContainer = document.getElementById("channelsContainer");
  ensureChannelsContainerDelegation(channelsContainer);
  timeColumn.innerHTML = "";
  channelsContainer.innerHTML = "";
  virtualState.mountedWrappers.clear();
  virtualState.canvasEl = null;
  virtualState.lastStartIdx = -1;
  virtualState.lastEndIdx = -1;
  virtualState.lastRawStart = 0;
  virtualState.lastRawEnd = 0;
  virtualState.lastPinnedId = null;

  const isHorizontal = state.currentLayout === "horizontal";
  const minuteScale = getEffectiveMinuteScale();

  if (isHorizontal) {
    epgGridEl.classList.add("layout-horizontal");
    timeColumn.className = "timeline-row";
  } else {
    epgGridEl.classList.remove("layout-horizontal");
    timeColumn.className = "time-column";
  }

  document.documentElement.style.setProperty(
    "--minute-height",
    `${state.currentMinuteHeight}px`,
  );
  document.documentElement.style.setProperty(
    "--minute-scale",
    `${minuteScale}px`,
  );
  document.documentElement.style.setProperty("--step-min", state.currentStepMin);

  const bounds = state.activeSingleChannelId
    ? null
    : getLocalDayBoundsTs(state.selectedDateStr);
  const totalMinutes = bounds ? bounds.totalMinutes : 1440;
  const slotDayStart = bounds ? bounds.dayStart : null;
  const timeFrag = document.createDocumentFragment();
  for (let min = 0; min < totalMinutes; min += state.currentStepMin) {
    let h;
    let m;
    if (slotDayStart) {
      const slotDate = new Date(slotDayStart.getTime() + min * 60000);
      h = slotDate.getHours();
      m = slotDate.getMinutes();
    } else {
      h = Math.floor(min / 60) % 24;
      m = min % 60;
    }
    const timeDiv = document.createElement("div");
    timeDiv.className = isHorizontal ? "timeline-slot" : "time-slot";
    if (m === 0) timeDiv.classList.add("full-hour");
    timeDiv.textContent = `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
    timeFrag.appendChild(timeDiv);
  }
  timeColumn.appendChild(timeFrag);

  const dateNavGroup = document.querySelector(".date-nav-group");
  if (dateNavGroup) {
    dateNavGroup.classList.toggle("u-hidden", !!state.activeSingleChannelId);
  }
  updateGridCornerButton();

  const activeBadge = document.getElementById("activeChannelBadge");
  const activeLogo = document.getElementById("activeChannelLogo");
  const activeName = document.getElementById("activeChannelName");
  const mobileActiveBadge = document.getElementById("mobileActiveChannelBadge");
  const mobileActiveLogo = document.getElementById("mobileActiveChannelLogo");
  const mobileActiveName = document.getElementById("mobileActiveChannelName");

  const activeSingleChannel = state.activeSingleChannelId
    ? state.epgData.channels.find((c) => c.id === state.activeSingleChannelId)
    : null;

  if (activeBadge) {
    if (activeSingleChannel) {
      const effectiveLogo = activeSingleChannel.cachedIcon || "";
      if (activeLogo) {
        if (effectiveLogo) {
          activeLogo.src = effectiveLogo;
          activeLogo.classList.remove("u-hidden");
        } else {
          activeLogo.classList.add("u-hidden");
        }
      }
      if (activeName) {
        activeName.textContent = activeSingleChannel.name;
      }
      activeBadge.classList.remove("u-hidden");
      activeBadge.title = t("grid_back_btn_title");
      activeBadge.onclick = () => {
        state.activeSingleChannelId = null;
        renderEPG();
        scrollToNow();
      };
    } else {
      activeBadge.classList.add("u-hidden");
    }
  }

  if (mobileActiveBadge) {
    if (isAndroidMultiViewMode() && activeSingleChannel) {
      const effectiveLogo = activeSingleChannel.cachedIcon || "";
      if (mobileActiveLogo) {
        if (effectiveLogo) {
          mobileActiveLogo.src = effectiveLogo;
          mobileActiveLogo.classList.remove("u-hidden");
        } else {
          mobileActiveLogo.classList.add("u-hidden");
          ensureChannelLogoCached(activeSingleChannel, (cachedSrc) => {
            if (
              state.activeSingleChannelId === activeSingleChannel.id &&
              cachedSrc &&
              mobileActiveLogo.isConnected
            ) {
              mobileActiveLogo.src = cachedSrc;
              mobileActiveLogo.classList.remove("u-hidden");
            }
          });
        }
      }
      if (mobileActiveName) {
        mobileActiveName.textContent = activeSingleChannel.name;
      }
      mobileActiveBadge.classList.remove("u-hidden");
      mobileActiveBadge.title = t("grid_back_btn_title");
      mobileActiveBadge.onclick = () => {
        state.activeSingleChannelId = null;
        resetMobileChromeVisibility();
        renderEPG();
        scrollToNow();
      };
    } else {
      mobileActiveBadge.classList.add("u-hidden");
    }
  }

  if (isAndroid()) {
    syncMobileBottomBarVisibility();
  }

  epgGridEl.classList.toggle("is-single-channel", !!state.activeSingleChannelId);

  if (state.activeSingleChannelId) {
    const channel = state.epgData.channels.find(
      (c) => c.id === state.activeSingleChannelId,
    );
    if (channel) {
      renderSingleChannelMultiDay(channel, filterText, isHorizontal, minuteScale, {
        preserveScroll: !!options.preserveScroll,
        prevScrollLeft,
        prevScrollTop,
      });
      return;
    }
    state.activeSingleChannelId = null;
    epgGridEl.classList.remove("is-single-channel");
    if (activeBadge) activeBadge.classList.add("u-hidden");
  }

  const activeBounds = bounds || getLocalDayBoundsTs(state.selectedDateStr);
  const visibleChannels = getFilteredVisibleChannels(filterText);
  const unitSize = isHorizontal ? channelRowHeight : channelColWidth;

  const canvas = document.createElement("div");
  canvas.className = "virtual-channels-canvas";
  if (isHorizontal) {
    canvas.style.height = `${visibleChannels.length * unitSize}px`;
    canvas.style.width = `${channelColWidth + totalMinutes * minuteScale}px`;
  } else {
    canvas.style.width = `${visibleChannels.length * unitSize}px`;
    canvas.style.height = `${headerHeight + totalMinutes * state.currentMinuteHeight}px`;
  }
  channelsContainer.appendChild(canvas);

  const idxById = new Map();
  visibleChannels.forEach((ch, idx) => idxById.set(ch.id, idx));

  virtualState.channels = visibleChannels;
  virtualState.channelIdxById = idxById;
  virtualState.canvasEl = canvas;
  virtualState.isHorizontal = isHorizontal;
  virtualState.minuteScale = minuteScale;
  virtualState.unitSize = unitSize;
  virtualState.totalMinutes = totalMinutes;
  virtualState.dayStart = activeBounds.dayStart;
  virtualState.dayEnd = activeBounds.dayEnd;
  virtualState.dayStartTs = activeBounds.dayStartTs;
  virtualState.dayEndTs = activeBounds.dayEndTs;
  virtualState.dateStr = activeBounds.dateStr;
  syncVirtualViewportMetrics(viewport, channelsContainer);

  if (!virtualState.resizeObserverAttached && viewport && typeof ResizeObserver === "function") {
    virtualState.resizeObserverAttached = true;
    const ro = new ResizeObserver(() => {
      if (state.activeSingleChannelId || !virtualState.canvasEl) return;
      const cc = document.getElementById("channelsContainer");
      syncVirtualViewportMetrics(viewport, cc);
      updateVisibleChannels({ force: true });
    });
    ro.observe(viewport);
  }

  if (!virtualState.scrollListenerAttached && viewport) {
    virtualState.scrollListenerAttached = true;
    viewport.addEventListener(
      "scroll",
      () => {
        if (state.activeSingleChannelId) return;
        if (!virtualState.isScrollingClassActive) {
          virtualState.isScrollingClassActive = true;
          viewport.classList.add("is-scrolling");
        }
        if (virtualState.scrollIdleTimer !== null) {
          clearTimeout(virtualState.scrollIdleTimer);
        }
        virtualState.scrollIdleTimer = setTimeout(() => {
          virtualState.scrollIdleTimer = null;
          if (virtualState.isScrollingClassActive) {
            virtualState.isScrollingClassActive = false;
            viewport.classList.remove("is-scrolling");
          }
        }, SCROLL_IDLE_MS);

        if (virtualState.scrollRafId !== null) return;
        virtualState.scrollRafId = requestAnimationFrame(() => {
          virtualState.scrollRafId = null;
          updateVisibleChannels();
        });
      },
      { passive: true },
    );
  }

  if (prevScrollLeft !== null && viewport) viewport.scrollLeft = prevScrollLeft;
  if (prevScrollTop !== null && viewport) viewport.scrollTop = prevScrollTop;

  updateVisibleChannels({ force: true, syncVisible: true });
  renderNowLine();
  scheduleDayPrewarm(renderEpoch);
}

function setSearchSpinnerVisible(visible) {
  const spinner = document.getElementById("searchSpinner");
  if (spinner) {
    spinner.classList.toggle("visible", !!visible);
  }
}

function scrollToGridHit(hit) {
  if (!hit || state.activeSingleChannelId) return;
  const viewport = document.getElementById("epgViewport");
  if (!viewport) return;

  const chIdx = virtualState.channelIdxById.get(hit.channelId);
  const startDate = new Date(hit.startTs * 1000);
  const startMin = startDate.getHours() * 60 + startDate.getMinutes();

  if (virtualState.isHorizontal) {
    viewport.scrollLeft = Math.max(0, startMin * virtualState.minuteScale - 300);
    if (chIdx !== undefined) {
      viewport.scrollTop = Math.max(0, chIdx * virtualState.unitSize - 80);
    }
  } else {
    viewport.scrollTop = Math.max(0, startMin * state.currentMinuteHeight - 150);
    if (chIdx !== undefined) {
      viewport.scrollLeft = Math.max(0, chIdx * virtualState.unitSize - 80);
    }
  }
  updateVisibleChannels();
}

function schedulePhase2GridSearch(rawQuery) {
  clearTimeout(phase2SearchTimer);
  const trimmed = (rawQuery || "").trim();
  if (!trimmed || state.activeSingleChannelId) {
    setSearchSpinnerVisible(false);
    return;
  }

  const mySeq = ++searchSeq;
  const myEpoch = renderEpoch;
  const targetSourceId = state.currentSourceId;
  const { dayStartTs, dayEndTs } = getLocalDayBoundsTs(state.selectedDateStr);

  phase2SearchTimer = setTimeout(async () => {
    if (mySeq !== searchSeq || state.currentSourceId !== targetSourceId) return;
    setSearchSpinnerVisible(true);
    try {
      const res = await invoke("search_epg_grid", {
        sourceId: targetSourceId,
        query: trimmed,
        dayStartTs,
        dayEndTs,
        includeDesc: true,
      });
      if (
        mySeq !== searchSeq ||
        state.currentSourceId !== targetSourceId ||
        state.activeSingleChannelId
      ) {
        return;
      }

      gridSearchState = {
        query: trimmed,
        matchedChannelIds: new Set(res?.matchedChannelIds || []),
        matchedTitleSet: new Set(res?.matchedTitles || []),
        firstHit: res?.firstHit || null,
      };

      // If renderEpoch matches and Phase 2 only adds programme hits, check if channel list changed
      const prevCount = virtualState.channels.length;
      const nextChannels = getFilteredVisibleChannels(trimmed.toLowerCase());
      if (
        myEpoch === renderEpoch &&
        prevCount === nextChannels.length &&
        nextChannels.every((c, idx) => c.id === virtualState.channels[idx]?.id)
      ) {
        refreshMountedProgramHighlights();
      } else {
        renderEPG({ preserveScroll: !res?.firstHit });
      }

      if (res?.firstHit) {
        scrollToGridHit(res.firstHit);
      }
    } catch (err) {
      console.error("EPG keresési hiba:", err);
    } finally {
      if (mySeq === searchSeq) {
        setSearchSpinnerVisible(false);
      }
    }
  }, 400);
}

function handleSearchInputChange(rawValue) {
  const trimmed = (rawValue || "").trim();
  searchSeq += 1;
  clearTimeout(phase2SearchTimer);
  setSearchSpinnerVisible(false);

  if (!trimmed) {
    gridSearchState = {
      query: "",
      matchedChannelIds: null,
      matchedTitleSet: null,
      firstHit: null,
    };
    renderEPG();
    return;
  }

  // Phase 1: Instant client-side channel filter + single-channel filter
  gridSearchState = {
    query: trimmed,
    matchedChannelIds: null,
    matchedTitleSet: null,
    firstHit: null,
  };
  renderEPG();

  // Phase 2: Debounced backend programme search
  if (!state.activeSingleChannelId) {
    schedulePhase2GridSearch(trimmed);
  }
}

export async function jumpToEpgAiring(airing) {
  if (isAndroidSingleColumnMode()) {
    return jumpMobileToEpgAiring(airing);
  }
  if (!airing || !airing.sourceId || !airing.channelId) return;

  const jumpOverlay = document.getElementById("epgJumpOverlay");
  const jumpOverlayText = document.getElementById("epgJumpOverlayText");
  if (jumpOverlayText) {
    const details = [airing.channelName, airing.sourceName].filter(Boolean).join(" · ");
    jumpOverlayText.textContent = details
      ? `${t("trakt_jumping_to_epg")} (${details})`
      : t("trakt_jumping_to_epg");
  }
  if (jumpOverlay) {
    jumpOverlay.classList.remove("u-hidden");
  }

  await new Promise((resolve) => requestAnimationFrame(resolve));

  try {
    clearActiveJumpFlash();
    const startDate = airing.startTs
      ? new Date(airing.startTs * 1000)
      : parseEPGDate(airing.start, airing.timeOffset || 0);
    const targetDateStr = formatLocalDateStr(startDate);
    const startMin = startDate.getHours() * 60 + startDate.getMinutes();

    hidePosterZoom();
    closeFixOverlay();
    detachFromModal();
    document.getElementById("modalOverlay").classList.remove("active");
    document.getElementById("favoritesModalOverlay")?.classList.remove("active");

    if (isTraktMode()) {
      exitTraktMode({ skipRender: true });
    }

    state.activeSingleChannelId = null;

    const searchInput = document.getElementById("searchInput");
    if (searchInput && searchInput.value.trim()) {
      const q = searchInput.value.trim();
      if (
        !fuzzySearchMatch(airing.title || "", q) &&
        !fuzzySearchMatch(airing.channelName || "", q, { minFuzzyLength: 6 })
      ) {
        searchInput.value = "";
        document.getElementById("clearSearchBtn")?.classList.add("u-hidden");
        gridSearchState = {
          query: "",
          matchedChannelIds: null,
          matchedTitleSet: null,
          firstHit: null,
        };
      }
    }

    if (state.currentSourceId !== airing.sourceId) {
      state.currentSourceId = airing.sourceId;
      const sourceSelect = document.getElementById("sourceSelect");
      if (sourceSelect) sourceSelect.value = state.currentSourceId;
      updateAllFavBtnState();
      invoke("set_setting", {
        key: "current_source_id",
        value: state.currentSourceId,
      }).catch(() => {});
      await fetchEPG({ skipScrollToNow: true, targetDateStr });
    } else {
      const dateSelect = document.getElementById("dateSelect");
      if (dateSelect) {
        const hasDate = Array.from(dateSelect.options).some(
          (o) => o.value === targetDateStr,
        );
        if (hasDate) {
          state.selectedDateStr = targetDateStr;
          dateSelect.value = targetDateStr;
          updateDateNavBtns();
        }
      } else {
        state.selectedDateStr = targetDateStr;
      }
      await ensureDayActiveChannels(state.currentSourceId, state.selectedDateStr);
      renderEPG({ preserveScroll: true });
    }

    const viewport = document.getElementById("epgViewport");
    if (viewport) {
      const targetIdx = virtualState.channels.findIndex(
        (c) =>
          c.id === airing.channelId ||
          c.id.endsWith(`::${airing.channelId}`),
      );
      if (virtualState.isHorizontal) {
        viewport.scrollLeft = Math.max(0, startMin * virtualState.minuteScale - 220);
        if (targetIdx !== -1) {
          viewport.scrollTop = Math.max(0, targetIdx * virtualState.unitSize - 80);
        }
      } else {
        viewport.scrollTop = Math.max(0, startMin * state.currentMinuteHeight - 120);
        if (targetIdx !== -1) {
          viewport.scrollLeft = Math.max(0, targetIdx * virtualState.unitSize - 80);
        }
      }

      await updateVisibleChannels({ awaitFetch: true });

      const matchedChannel = targetIdx !== -1 ? virtualState.channels[targetIdx] : null;
      const wrapper = matchedChannel
        ? virtualState.mountedWrappers.get(matchedChannel.id)
        : null;
      if (wrapper) {
        const progs = Array.from(wrapper.querySelectorAll(".programme"));
        let targetProgEl = null;
        let bestDiff = Infinity;
        for (const el of progs) {
          const pd = el._progData;
          if (!pd || !pd.prog) continue;
          if (pd.prog.title === airing.title) {
            const diff = Math.abs(pd.prog.start.getTime() - startDate.getTime());
            if (diff < bestDiff) {
              bestDiff = diff;
              targetProgEl = el;
            }
          }
        }
        if (targetProgEl) {
          if (virtualState.isHorizontal) {
            viewport.scrollLeft = Math.max(0, targetProgEl.offsetLeft - 220);
          } else {
            viewport.scrollTop = Math.max(0, targetProgEl.offsetTop - 120);
          }
          const pd = targetProgEl._progData;
          if (pd?.prog) {
            setActiveJumpFlash({
              sourceId: pd.progSourceId,
              channelId: pd.progChannelId,
              title: pd.prog.title,
              startMs: pd.prog.start.getTime(),
            });
          }
          targetProgEl.classList.remove("trakt-jump-flash");
          void targetProgEl.offsetWidth;
          targetProgEl.classList.add("trakt-jump-flash");
        }
      }
    }
  } finally {
    if (jumpOverlay) {
      jumpOverlay.classList.add("u-hidden");
    }
  }
}

export async function refreshEpgAfterWatchlistChange({ rerender = true } = {}) {
  cancelDayPrewarm();
  clearDetachedWrapperCache();
  windowProgramCache.clear();
  singleChannelProgCache.clear();
  inflightChunks.clear();

  if (isAndroidSingleColumnMode()) {
    await refreshMobileEpgAfterWatchlistChange({ rerender });
    return;
  }

  if (rerender && state.currentSourceId && state.epgData?.channels?.length > 0) {
    renderEPG({ preserveScroll: true });
  }
}

export function refreshMountedChannelHeader(channel) {
  if (!channel) return;
  clearDetachedWrapperCache();
  const wrapper = virtualState.mountedWrappers.get(channel.id);
  if (wrapper && wrapper.isConnected) {
    const badge = wrapper.querySelector(".channel-name-badge");
    if (badge) {
      badge.title = channel.originalName || channel.name || "";
      const nameSpan = badge.querySelector("span");
      if (nameSpan) {
        nameSpan.textContent = channel.name || "";
      }
      badge.querySelector(".channel-header-logo")?.remove();
      if (channel.cachedIcon) {
        appendSafeImage(badge, channel.cachedIcon, {
          className: "channel-header-logo",
          prepend: true,
        });
      }
    }
  }
  if (state.activeSingleChannelId === channel.id) {
    const activeName = document.getElementById("activeChannelName");
    const activeLogo = document.getElementById("activeChannelLogo");
    if (activeName) activeName.textContent = channel.name || "";
    if (activeLogo) {
      if (channel.cachedIcon) {
        activeLogo.src = channel.cachedIcon;
        activeLogo.classList.remove("u-hidden");
      } else {
        activeLogo.classList.add("u-hidden");
      }
    }
    const mobileActiveName = document.getElementById("mobileActiveChannelName");
    const mobileActiveLogo = document.getElementById("mobileActiveChannelLogo");
    if (mobileActiveName) mobileActiveName.textContent = channel.name || "";
    if (mobileActiveLogo) {
      if (channel.cachedIcon) {
        mobileActiveLogo.src = channel.cachedIcon;
        mobileActiveLogo.classList.remove("u-hidden");
      } else {
        mobileActiveLogo.classList.add("u-hidden");
      }
    }
  }
}

export function refreshMountedFavoriteStates(title = null, favKey = null) {
  if (isAndroidSingleColumnMode()) {
    refreshMobileFavoriteStates(title, favKey);
    return;
  }
  clearDetachedWrapperCache();
  const container = document.getElementById("channelsContainer");
  if (!container) return;
  const progs = container.querySelectorAll(".programme");
  for (const el of progs) {
    const pd = el._progData;
    if (!pd?.prog) continue;
    if (
      title &&
      pd.prog.title !== title &&
      (!favKey || pd.prog.favKey !== favKey)
    ) {
      continue;
    }
    const isFav = isProgrammeFavorite(pd.prog.title, pd.prog.favKey);
    if (pd.isFav === isFav) continue;
    pd.isFav = isFav;
    el.classList.toggle("favorite", isFav);
    const star = el.querySelector(".fav-star");
    if (star) {
      star.classList.toggle("active", isFav);
    }
  }
}

export function refreshMountedCalendarBadge(epgKey, added) {
  if (!epgKey) return;
  if (isAndroidSingleColumnMode()) {
    refreshMobileCalendarBadge(epgKey, added);
    return;
  }
  clearDetachedWrapperCache();
  const container = document.getElementById("channelsContainer");
  if (!container) return;
  const progs = container.querySelectorAll(".programme");
  for (const el of progs) {
    const pd = el._progData;
    if (!pd || pd.epgKey !== epgKey) continue;
    pd.isGoogleCal = !!added;
    let badges = el.querySelector(".prog-corner-badges");
    const existing = badges?.querySelector(".google-cal-epg-badge");
    if (added) {
      if (!badges) {
        badges = document.createElement("div");
        badges.className = "prog-corner-badges";
        el.appendChild(badges);
      }
      if (!existing) {
        const span = document.createElement("span");
        span.className = "google-cal-epg-badge";
        span.title = t("google_calendar_epg_tooltip");
        span.innerHTML = getGoogleCalendarIconSvg(new Date().getDate(), 12);
        badges.prepend(span);
      }
    } else if (existing) {
      existing.remove();
      if (badges && badges.children.length === 0) {
        badges.remove();
      }
    }
  }
}

function ensureChannelsContainerDelegation(container) {
  if (!container || container._progDelegationAttached) return;
  container._progDelegationAttached = true;
  container.addEventListener("click", (e) => {
    const star = e.target.closest(".fav-star");
    if (star) {
      const progEl = star.closest(".programme");
      const pd = progEl?._progData;
      if (pd?.prog) {
        e.stopPropagation();
        toggleFavorite(pd.prog.title, pd.prog.favKey || null);
      }
      return;
    }
    const progEl = e.target.closest(".programme");
    if (!progEl) return;
    if (progEl.classList.contains("trakt-jump-flash")) {
      e.stopPropagation();
      clearActiveJumpFlash();
      return;
    }
    const pd = progEl._progData;
    if (!pd?.prog) return;
    const { prog, channel, startStr, stopStr, progSourceId, progChannelId } = pd;
    const srcObj = state.sources.find((s) => s.id === progSourceId);
    openModal(prog.title, `${startStr} - ${stopStr}`, prog.desc, channel, {
      descTruncated: !!prog.descTruncated,
      favKey: prog.favKey || null,
      progMeta: {
        id: prog.id ?? null,
        sourceId: progSourceId,
        channelId: progChannelId,
        startTs: prog.startTs ?? Math.floor(prog.start.getTime() / 1000),
      },
      airing: {
        sourceId: progSourceId,
        channelId: progChannelId,
        startDate: prog.start,
        stopDate: prog.stop,
        channelName: channel?.name || "",
        sourceName: channel?.sourceName || srcObj?.name || "",
      },
    });
  });
}

export function isFavoriteTitle(title, favKey = null) {
  return isProgrammeFavorite(title, favKey);
}

export function renderNowLine() {
  document
    .querySelectorAll(".now-line, .now-line-vertical")
    .forEach((el) => el.remove());

  const now = new Date();
  const todayStr = formatLocalDateStr(now);

  if (state.activeSingleChannelId) {
    const todayWrapper = document
      .getElementById("channelsContainer")
      ?.querySelector(`[data-date-str="${todayStr}"]`);
    if (!todayWrapper) return;

    const todayStart = new Date(`${todayStr}T00:00:00`);
    const currentMin = Math.max(0, (now.getTime() - todayStart.getTime()) / 60000);

    if (state.currentLayout === "horizontal") {
      const progGrid = todayWrapper.querySelector(".channel-row-programmes");
      if (!progGrid) return;
      const minuteScale = getEffectiveMinuteScale();
      const leftPx = currentMin * minuteScale;
      const line = document.createElement("div");
      line.className = "now-line-vertical";
      line.style.left = `${leftPx}px`;
      progGrid.appendChild(line);
    } else {
      const progGrid = todayWrapper.querySelector(".programme-grid");
      if (!progGrid) return;
      const topPx = currentMin * state.currentMinuteHeight;
      const line = document.createElement("div");
      line.className = "now-line";
      line.style.top = `${topPx}px`;
      progGrid.appendChild(line);
    }
    return;
  }

  if (state.selectedDateStr === todayStr) {
    const todayStart = virtualState.dayStart || new Date(`${todayStr}T00:00:00`);
    const currentMin = Math.max(0, (now.getTime() - todayStart.getTime()) / 60000);
    const container = document.getElementById("channelsContainer");
    if (!container) return;

    if (state.currentLayout === "horizontal") {
      const channelColWidth =
        parseInt(
          getComputedStyle(document.documentElement).getPropertyValue(
            "--channel-col-width",
          ),
          10,
        ) || 300;
      const minuteScale = getEffectiveMinuteScale();
      const leftPx = currentMin * minuteScale + channelColWidth;
      const line = document.createElement("div");
      line.className = "now-line-vertical";
      line.style.left = `${leftPx}px`;
      container.appendChild(line);
    } else {
      const headerHeight =
        parseInt(
          getComputedStyle(document.documentElement).getPropertyValue(
            "--header-height",
          ),
          10,
        ) || 80;
      const topPx = currentMin * state.currentMinuteHeight + headerHeight;
      const line = document.createElement("div");
      line.className = "now-line";
      line.style.top = `${topPx}px`;
      container.appendChild(line);
    }
  }
}

export function hasDesktopGridDataForCurrentSource() {
  return Boolean(
    state.epgData &&
      Array.isArray(state.epgData.channels) &&
      state.epgData.channels.length > 0 &&
      state.currentSourceId &&
      sourceMetaCache.has(state.currentSourceId),
  );
}

export function getVisibleMinuteOfDay() {
  const viewport = document.getElementById("epgViewport");
  if (!viewport) return null;
  if (state.currentLayout === "horizontal") {
    const scale = getEffectiveMinuteScale();
    if (!scale) return null;
    const anchorPx = viewport.scrollLeft + Math.min(200, (viewport.clientWidth || 0) * 0.25);
    return Math.max(0, Math.min(1439, anchorPx / scale));
  }
  const scale = state.currentMinuteHeight || 2;
  const anchorPx = viewport.scrollTop + Math.min(160, (viewport.clientHeight || 0) * 0.25);
  return Math.max(0, Math.min(1439, anchorPx / scale));
}

export function scrollToMinuteOfDay(minute) {
  const viewport = document.getElementById("epgViewport");
  if (!viewport || !Number.isFinite(minute)) return;
  requestAnimationFrame(() => {
    if (state.currentLayout === "horizontal") {
      const scale = getEffectiveMinuteScale();
      viewport.scrollLeft = Math.max(
        0,
        minute * scale - Math.min(200, (viewport.clientWidth || 0) * 0.25),
      );
    } else {
      const scale = state.currentMinuteHeight || 2;
      viewport.scrollTop = Math.max(
        0,
        minute * scale - Math.min(160, (viewport.clientHeight || 0) * 0.25),
      );
    }
  });
}

export function scrollToNow() {
  if (isAndroidSingleColumnMode()) {
    scrollMobileToNow();
    return;
  }
  const viewport = document.getElementById("epgViewport");
  if (!viewport) return;

  const now = new Date();
  const todayStr = formatLocalDateStr(now);

  if (state.activeSingleChannelId) {
    const todayWrapper = document
      .getElementById("channelsContainer")
      ?.querySelector(`[data-date-str="${todayStr}"]`);
    const todayStart = new Date(`${todayStr}T00:00:00`);
    const currentMin = Math.max(0, (now.getTime() - todayStart.getTime()) / 60000);

    if (state.currentLayout === "horizontal") {
      const minuteScale = getEffectiveMinuteScale();
      const channelColWidth =
        parseInt(
          getComputedStyle(document.documentElement).getPropertyValue(
            "--channel-col-width",
          ),
          10,
        ) || 300;
      const timelineW = Math.max(200, (viewport.clientWidth || 800) - channelColWidth);
      const leadPx = Math.min(260, Math.round(timelineW * 0.35));
      viewport.scrollLeft = Math.max(0, currentMin * minuteScale - leadPx);
      if (todayWrapper) {
        viewport.scrollTop = Math.max(0, todayWrapper.offsetTop);
      }
    } else {
      viewport.scrollTop = Math.max(0, currentMin * state.currentMinuteHeight - 200);
      if (todayWrapper) {
        viewport.scrollLeft = Math.max(0, todayWrapper.offsetLeft - 80);
      }
    }
    return;
  }

  if (state.currentLayout === "horizontal") {
    const minuteScale = getEffectiveMinuteScale();
    if (isAndroid()) {
      const channelColWidth =
        parseInt(
          getComputedStyle(document.documentElement).getPropertyValue(
            "--channel-col-width",
          ),
          10,
        ) || 300;
      const timelineW = Math.max(200, (viewport.clientWidth || 800) - channelColWidth);
      const leadPx = Math.min(260, Math.round(timelineW * 0.35));
      const dayStart = new Date(`${todayStr}T00:00:00`);
      const nowMin = Math.max(0, (now.getTime() - dayStart.getTime()) / 60000);
      viewport.scrollLeft = Math.max(0, nowMin * minuteScale - leadPx);
      return;
    }

    let earliestStartMin = null;
    if (
      state.selectedDateStr === todayStr &&
      state.epgData.earliestActualStartTs !== null &&
      state.epgData.earliestActualStartTs !== undefined
    ) {
      const dayStart = new Date(`${todayStr}T00:00:00`);
      const effDate = new Date(state.epgData.earliestActualStartTs * 1000);
      earliestStartMin =
        effDate <= dayStart
          ? 0
          : (effDate.getTime() - dayStart.getTime()) / 60000;
    }

    if (earliestStartMin !== null && earliestStartMin > 0) {
      // If earliest programme on today starts close to or before now, align near now; otherwise earliest start
      const dayStart = new Date(`${todayStr}T00:00:00`);
      const nowMin = Math.max(0, (now.getTime() - dayStart.getTime()) / 60000);
      const targetMin = Math.max(earliestStartMin, nowMin - 90);
      viewport.scrollLeft = Math.max(0, targetMin * minuteScale);
    } else {
      const nowLine = document.querySelector(".now-line-vertical");
      if (nowLine) {
        viewport.scrollLeft = Math.max(0, nowLine.offsetLeft - 350);
      }
    }
  } else {
    const nowLine = document.querySelector(".now-line");
    if (nowLine) {
      viewport.scrollTop = Math.max(0, nowLine.offsetTop - 200);
    }
  }
}

function getEffectiveMinuteScale() {
  if (state.currentLayout === "horizontal") {
    return (
      HORIZONTAL_SCALE_MAP[state.currentStepMin] ||
      state.currentMinuteHeight * 2
    );
  }
  return state.currentMinuteHeight;
}

function setupViewportPan() {
  const viewport = document.getElementById("epgViewport");
  if (!viewport) return;
  let isPanning = false;
  let hasDragged = false;
  let panStartX = 0;
  let panStartY = 0;
  let panScrollLeft = 0;
  let panScrollTop = 0;
  let panPointerId = null;
  let panRafId = null;
  let latestPanX = 0;
  let latestPanY = 0;

  const applyPanScroll = () => {
    panRafId = null;
    if (!isPanning) return;
    viewport.scrollLeft = panScrollLeft - (latestPanX - panStartX);
    viewport.scrollTop = panScrollTop - (latestPanY - panStartY);
  };

  viewport.addEventListener("pointerdown", (e) => {
    if (isAndroid() && e.pointerType !== "mouse") return;
    if (e.button !== 0) return;

    if (
      e.target.closest(".channel-header-item") ||
      e.target.closest(".channel-row-header") ||
      e.target.closest(".fav-star") ||
      e.target.closest(".grid-home-btn") ||
      e.target.closest(".channel-all-progs-badge")
    ) {
      return;
    }

    isPanning = false;
    hasDragged = false;
    panStartX = e.clientX;
    panStartY = e.clientY;
    latestPanX = e.clientX;
    latestPanY = e.clientY;
    panScrollLeft = viewport.scrollLeft;
    panScrollTop = viewport.scrollTop;
    panPointerId = e.pointerId;
  });

  viewport.addEventListener("pointermove", (e) => {
    if (panPointerId === null || e.pointerId !== panPointerId) return;
    if (e.buttons === 0) {
      endPan(e);
      return;
    }

    latestPanX = e.clientX;
    latestPanY = e.clientY;
    const dx = latestPanX - panStartX;
    const dy = latestPanY - panStartY;

    if (!hasDragged && Math.hypot(dx, dy) > 5) {
      hasDragged = true;
      isPanning = true;
      try {
        viewport.setPointerCapture(panPointerId);
      } catch (_err) {}
      viewport.classList.add("is-panning");
    }

    if (isPanning && panRafId === null) {
      panRafId = requestAnimationFrame(applyPanScroll);
    }
  });

  const endPan = (e) => {
    if (
      panPointerId === null ||
      (e.pointerId !== undefined && e.pointerId !== panPointerId)
    ) {
      return;
    }

    if (panRafId !== null) {
      cancelAnimationFrame(panRafId);
      panRafId = null;
      if (isPanning) {
        viewport.scrollLeft = panScrollLeft - (latestPanX - panStartX);
        viewport.scrollTop = panScrollTop - (latestPanY - panStartY);
      }
    }

    if (hasDragged) {
      try {
        viewport.releasePointerCapture(panPointerId);
      } catch (_err) {}
      viewport.classList.remove("is-panning");
    }

    isPanning = false;
    panPointerId = null;

    if (hasDragged) {
      setTimeout(() => {
        hasDragged = false;
      }, 100);
    }
  };

  viewport.addEventListener("pointerup", endPan);
  viewport.addEventListener("pointercancel", endPan);

  viewport.addEventListener(
    "click",
    (e) => {
      if (hasDragged) {
        e.stopPropagation();
        e.preventDefault();
        hasDragged = false;
      }
    },
    true,
  );
}

export async function setGridTimeStep(stepMin) {
  const parsed = parseInt(stepMin, 10);
  if (Number.isNaN(parsed)) return;
  state.currentStepMin = parsed;
  state.currentMinuteHeight = VIEW_HEIGHT_MAP[state.currentStepMin] || 2;
  const viewSelect = document.getElementById("viewSelect");
  if (viewSelect && String(viewSelect.value) !== String(parsed)) {
    viewSelect.value = String(parsed);
  }
  try {
    await invoke("set_setting", {
      key: "view_step_min",
      value: String(state.currentStepMin),
    });
    await invoke("set_setting", {
      key: "view_minute_height",
      value: String(state.currentMinuteHeight),
    });
  } catch (err) {
    console.warn("[EPG] set_setting timeStep hiba:", err);
  }
  renderEPG({ preserveScroll: true });
}

export async function jumpToTodayNow() {
  const todayStr = formatLocalDateStr(new Date());
  let didRender = false;
  if (!state.activeSingleChannelId) {
    const dateSelect = document.getElementById("dateSelect");
    const hasToday =
      dateSelect &&
      Array.from(dateSelect.options).some((o) => o.value === todayStr);
    if (hasToday && state.selectedDateStr !== todayStr) {
      state.selectedDateStr = todayStr;
      dateSelect.value = state.selectedDateStr;
      updateDateNavBtns();
      if (isAndroid()) {
        syncMobileDateSelectFromDesktop();
      }
      await ensureDayActiveChannels(state.currentSourceId, todayStr);
      renderEPG();
      didRender = true;
    }
  }
  scrollToNow();
  if (didRender) {
    requestAnimationFrame(() => scrollToNow());
  }
}

export function initEpg() {
  const mainSearchInput = document.getElementById("searchInput");
  const mainClearBtn = document.getElementById("clearSearchBtn");
  attachLiveSearchInput({
    input: mainSearchInput,
    clearBtn: mainClearBtn,
    debounceMs: 100,
    onFilter: (value) => handleSearchInputChange(value),
  });

  const viewSelect = document.getElementById("viewSelect");
  if (viewSelect) {
    viewSelect.onchange = (e) => setGridTimeStep(e.target.value);
  }

  const layoutToggleBtn = document.getElementById("layoutToggleBtn");
  if (layoutToggleBtn) {
    layoutToggleBtn.onclick = async () => {
      state.currentLayout =
        state.currentLayout === "horizontal" ? "vertical" : "horizontal";
      await invoke("set_setting", {
        key: "view_layout",
        value: state.currentLayout,
      });
      updateLayoutButtonUi();
      renderEPG();
    };
  }

  setupViewportPan();

  const gridHomeBtn = document.getElementById("gridHomeBtn");
  if (gridHomeBtn) {
    gridHomeBtn.onclick = (e) => {
      e.stopPropagation();
      if (state.activeSingleChannelId) {
        state.activeSingleChannelId = null;
        if (isAndroid()) {
          resetMobileChromeVisibility();
        }
        renderEPG();
        scrollToNow();
      } else {
        const viewport = document.getElementById("epgViewport");
        if (viewport) {
          if (state.currentLayout === "horizontal") {
            viewport.scrollTop = 0;
          } else {
            viewport.scrollLeft = 0;
          }
        }
        scrollToNow();
      }
    };
    const gridCorner = document.getElementById("gridCorner");
    if (gridCorner) {
      gridCorner.addEventListener("click", (e) => {
        if (e.target === gridCorner) {
          gridHomeBtn.click();
        }
      });
    }
  }

  document.getElementById("nowBtn").onclick = () => jumpToTodayNow();

  setInterval(() => {
    if (typeof document !== "undefined" && document.hidden) return;
    renderNowLine();
  }, 60000);
  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden && !document.body.classList.contains("platform-android")) {
        renderNowLine();
      }
    });
  }
}
