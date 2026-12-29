import { state, invoke, isProgrammeFavorite } from "../application/state.js";
import { t } from "../application/i18n.js";
import {
  iconHtml,
  openChannelEditModal,
  formatDayHeader,
  updateAllFavBtnState,
  renderEmptySourcesState,
  renderEmptyFavoritesState,
  escapeHtml,
  appendSafeImage,
  showConfirm,
  showAlert,
  formatBackendError,
} from "../application/ui.js";
import { downloadSource } from "../application/sources.js";
import { ensureChannelLogoCached } from "../application/channels.js";
import { toggleFavorite } from "../application/favorites.js";
import { openModal } from "../application/modal.js";
import {
  parseEPGDate,
  formatLocalDateStr,
  setupDateSelector,
  computeProgrammeSpanMinutes,
  invalidateEpgSourceCache,
} from "../application/epg.js";
import {
  isTraktMode,
  exitTraktMode,
  detachFromModal,
} from "../trakt/trakt-ui.js";
import {
  prepareCalendarMatchesForEpg,
  isOnGoogleCalendar,
  detachGoogleCalendarFromModal,
} from "../google/google-ui.js";
import {
  buildCalendarEpgKey,
  getGoogleCalendarIconSvg,
} from "../google/google-calendar-utils.js";
import { hidePosterZoom, closeFixOverlay } from "../tmdb/tmdb.js";
import { openMobileChannelSheet } from "./mobile-channel-sheet.js";
import { resetMobileChromeVisibility } from "./mobile-scroll-chrome.js";

const MOBILE_JUMP_FLASH_DURATION_MS = 10000;

const mobileEpgState = {
  channels: [],
  activeChannelId: null,
  activeProgrammes: [],
  dates: [],
  searchQuery: "",
  searchHits: null,
  fetchGen: 0,
  progGen: 0,
  searchGen: 0,
  swipeBound: false,
  nowTimer: null,
  jumpFlashTarget: null,
  jumpFlashTimer: null,
  pendingSlideDir: 0,
};

function clearMobileJumpFlash() {
  if (mobileEpgState.jumpFlashTimer !== null) {
    clearTimeout(mobileEpgState.jumpFlashTimer);
    mobileEpgState.jumpFlashTimer = null;
  }
  mobileEpgState.jumpFlashTarget = null;
  document
    .querySelectorAll("#mobileEpgStage .mobile-prog-card.trakt-jump-flash")
    .forEach((el) => el.classList.remove("trakt-jump-flash"));
}

function setMobileJumpFlash(target) {
  clearMobileJumpFlash();
  if (!target) return;
  mobileEpgState.jumpFlashTarget = {
    ...target,
    expiresAt: Date.now() + MOBILE_JUMP_FLASH_DURATION_MS,
  };
  mobileEpgState.jumpFlashTimer = setTimeout(() => {
    clearMobileJumpFlash();
  }, MOBILE_JUMP_FLASH_DURATION_MS);
}

function getVisibleChannels() {
  return mobileEpgState.channels.filter((c) => !c.isHidden);
}

export function getActiveMobileChannel() {
  const visible = getVisibleChannels();
  if (visible.length === 0) return null;
  return (
    visible.find((c) => c.id === mobileEpgState.activeChannelId) || visible[0]
  );
}

export function getMobileSearchQuery() {
  return mobileEpgState.searchQuery;
}

export function setMobileSearchQuery(q) {
  mobileEpgState.searchQuery = (q || "").trim();
}

function getMobileMinuteHeight() {
  return Math.max(state.currentMinuteHeight || 2, 1.2);
}

function resolveInitialMobileChannelId(visibleChannels, preferredId = null) {
  if (!visibleChannels || visibleChannels.length === 0) return null;
  if (preferredId && visibleChannels.some((c) => c.id === preferredId)) {
    return preferredId;
  }
  if (
    mobileEpgState.activeChannelId &&
    visibleChannels.some((c) => c.id === mobileEpgState.activeChannelId)
  ) {
    return mobileEpgState.activeChannelId;
  }
  const savedKey = `mobile_last_channel_${state.currentSourceId}`;
  const savedId = state.settings?.[savedKey];
  if (savedId && visibleChannels.some((c) => c.id === savedId)) {
    return savedId;
  }
  return visibleChannels[0].id;
}

const MAX_MOBILE_CH_CACHE = 8;
const mobileChannelProgCache = new Map();
let persistChannelTimer = null;
let mobilePrefetchTimer = null;

function setMobileProgLru(key, value) {
  if (mobileChannelProgCache.has(key)) {
    mobileChannelProgCache.delete(key);
  } else if (mobileChannelProgCache.size >= MAX_MOBILE_CH_CACHE) {
    const oldest = mobileChannelProgCache.keys().next().value;
    mobileChannelProgCache.delete(oldest);
  }
  mobileChannelProgCache.set(key, value);
}

function getMobileProgLru(key) {
  if (!mobileChannelProgCache.has(key)) return null;
  const val = mobileChannelProgCache.get(key);
  mobileChannelProgCache.delete(key);
  mobileChannelProgCache.set(key, val);
  return val;
}

export function invalidateMobileEpgCache(sourceId = null) {
  if (!sourceId) {
    mobileChannelProgCache.clear();
    return;
  }
  const prefix = `${sourceId}|`;
  const favPrefix = "__ALL_FAVORITES__|";
  for (const k of Array.from(mobileChannelProgCache.keys())) {
    if (k.startsWith(prefix) || k.startsWith(favPrefix)) {
      mobileChannelProgCache.delete(k);
    }
  }
}

function persistMobileLastChannel(channelId) {
  if (!state.currentSourceId || !channelId) return;
  const srcId = state.currentSourceId;
  const key = `mobile_last_channel_${srcId}`;
  state.settings[key] = channelId;
  clearTimeout(persistChannelTimer);
  persistChannelTimer = setTimeout(() => {
    invoke("set_setting", { key, value: String(channelId) }).catch(() => {});
  }, 400);
}

export function syncMobileBottomBarVisibility() {
  const bottomBar = document.getElementById("mobileEpgBottomBar");
  const dateRow = document.getElementById("mobileDateRow");
  const searchRow = document.getElementById("mobileSearchRow");
  const singleNowBtn = document.getElementById("mobileSingleNowBtn");
  if (!bottomBar) return;

  const isSearchOpen = !!(searchRow && !searchRow.classList.contains("u-hidden"));
  const isSearchMode = mobileEpgState.searchQuery.length > 0 || isSearchOpen;
  const hasDates = !!(
    (mobileEpgState.dates && mobileEpgState.dates.length > 0) ||
    (state.epgData?.dates && state.epgData.dates.length > 0)
  );
  const showDateRow =
    !isSearchMode &&
    !!state.currentSourceId &&
    hasDates &&
    !state.activeSingleChannelId;
  const showSingleNow =
    !isSearchMode &&
    !!state.currentSourceId &&
    !!state.activeSingleChannelId;

  if (dateRow) {
    dateRow.classList.toggle("u-hidden", !showDateRow);
  }
  if (singleNowBtn) {
    singleNowBtn.classList.toggle("u-hidden", !showSingleNow);
  }
  bottomBar.classList.toggle("u-hidden", !showDateRow && !isSearchOpen);
}

export function updateMobileChannelBar() {
  const bar = document.getElementById("mobileChannelBar");
  if (!bar) return;

  const visible = getVisibleChannels();
  const ch = getActiveMobileChannel();
  const isSearchMode = mobileEpgState.searchQuery.length > 0;
  syncMobileBottomBarVisibility();

  if (!ch || !state.currentSourceId || isSearchMode) {
    bar.classList.add("u-hidden");
    return;
  }
  bar.classList.remove("u-hidden");

  const pickerLogo = document.getElementById("mobileChannelLogo");
  const pickerName = document.getElementById("mobileChannelName");
  const pickerHint = document.getElementById("mobileChannelHint");
  const favBtn = document.getElementById("mobileChannelFavBtn");
  const multiDayBtn = document.getElementById("mobileChannelMultiDayBtn");
  const prevBtn = document.getElementById("mobilePrevChannelBtn");
  const nextBtn = document.getElementById("mobileNextChannelBtn");

  if (pickerLogo) {
    const mountPickerLogo = (src) => {
      pickerLogo.innerHTML = "";
      const img = appendSafeImage(pickerLogo, src, {
        className: "mobile-channel-bar-img",
      });
      if (!img) {
        pickerLogo.innerHTML = iconHtml("device-tv", 18);
        return;
      }
      img.onerror = () => {
        img.onerror = null;
        pickerLogo.innerHTML = iconHtml("device-tv", 18);
        if (!ch._logoRetried) {
          ch._logoRetried = true;
          ch.cachedIcon = null;
          ensureChannelLogoCached(
            ch,
            (freshSrc) => {
              if (getActiveMobileChannel()?.id === ch.id && freshSrc) {
                mountPickerLogo(freshSrc);
              }
            },
            { forceRetry: true },
          );
        }
      };
    };

    const logoSrc = ch.cachedIcon || "";
    if (logoSrc) {
      mountPickerLogo(logoSrc);
    } else {
      pickerLogo.innerHTML = iconHtml("device-tv", 18);
      ensureChannelLogoCached(ch, (cachedSrc) => {
        if (getActiveMobileChannel()?.id === ch.id && cachedSrc) {
          mountPickerLogo(cachedSrc);
        }
      });
    }
  }

  if (pickerName) pickerName.textContent = ch.name || "";
  if (pickerHint) {
    const idx = visible.findIndex((c) => c.id === ch.id);
    const pos = idx >= 0 ? `${idx + 1}/${visible.length}` : "";
    const srcName = ch.sourceName
      || state.sources.find((s) => s.id === state.currentSourceId)?.name
      || "";
    pickerHint.textContent = pos && srcName
      ? `${pos} · ${srcName}`
      : pos || srcName;
  }

  if (favBtn) {
    favBtn.classList.toggle("active", !!ch.isFavorite);
    favBtn.innerHTML = iconHtml(ch.isFavorite ? "star-filled" : "star", 16);
    favBtn.title = t("toggle_channel_fav");
  }

  if (multiDayBtn) {
    const isMulti = state.activeSingleChannelId === ch.id;
    multiDayBtn.classList.toggle("active", isMulti);
    multiDayBtn.innerHTML = iconHtml("calendar-event", 16);
    multiDayBtn.title = t("mobile_multiday_title");
  }

  const disableNav = visible.length <= 1;
  if (prevBtn) prevBtn.disabled = disableNav;
  if (nextBtn) nextBtn.disabled = disableNav;
}

function buildDayDatesFromProgrammes(progs) {
  const dateSet = new Set();
  for (const p of progs) {
    if (!p.start || isNaN(p.start.getTime())) continue;
    dateSet.add(formatLocalDateStr(p.start));
    const endValid =
      p.stop && !isNaN(p.stop.getTime()) && p.stop.getTime() > p.start.getTime();
    const lastDate = endValid ? new Date(p.stop.getTime() - 1) : p.start;
    const lastKey = formatLocalDateStr(lastDate);
    if (lastKey !== formatLocalDateStr(p.start)) {
      dateSet.add(lastKey);
    }
  }
  return Array.from(dateSet).sort();
}

export function syncMobileDateSelectFromDesktop() {
  const desktopSel = document.getElementById("dateSelect");
  const mobileSel = document.getElementById("mobileDateSelect");
  const prevBtn = document.getElementById("mobilePrevDayBtn");
  const nextBtn = document.getElementById("mobileNextDayBtn");
  if (!desktopSel || !mobileSel) return;

  mobileSel.innerHTML = "";
  Array.from(desktopSel.options).forEach((opt) => {
    const cloned = document.createElement("option");
    cloned.value = opt.value;
    cloned.textContent = opt.textContent;
    mobileSel.appendChild(cloned);
  });
  mobileSel.value = desktopSel.value;

  const count = mobileSel.options.length;
  const idx = mobileSel.selectedIndex;
  if (prevBtn) prevBtn.disabled = idx <= 0;
  if (nextBtn) nextBtn.disabled = idx < 0 || idx >= count - 1;
}

function scheduleMobileAdjacentPrefetch(sourceId, activeChannelId) {
  clearTimeout(mobilePrefetchTimer);
  const visible = getVisibleChannels();
  if (!sourceId || !activeChannelId || visible.length <= 1) return;
  const idx = visible.findIndex((c) => c.id === activeChannelId);
  if (idx < 0) return;

  const targets = [];
  if (idx - 1 >= 0) targets.push(visible[idx - 1].id);
  if (idx + 1 < visible.length) targets.push(visible[idx + 1].id);
  const uniqueTargets = targets.filter(
    (cid) =>
      cid !== activeChannelId &&
      !mobileChannelProgCache.has(`${sourceId}|${cid}`),
  );
  if (uniqueTargets.length === 0) return;

  mobilePrefetchTimer = setTimeout(() => {
    if (state.currentSourceId !== sourceId || mobileEpgState.activeChannelId !== activeChannelId) {
      return;
    }
    const currentSrcObj = state.sources.find((s) => s.id === sourceId);
    const defaultOffset = currentSrcObj ? currentSrcObj.timeOffset || 0 : 0;
    for (const cid of uniqueTargets) {
      const ck = `${sourceId}|${cid}`;
      if (mobileChannelProgCache.has(ck)) continue;
      invoke("get_channel_programmes", {
        sourceId,
        channelId: cid,
        dateStr: null,
      })
        .then((rawProgs) => {
          if (state.currentSourceId !== sourceId) return;
          const parsed = (rawProgs || []).map((p) => {
            const offset =
              sourceId === "__ALL_FAVORITES__" &&
              p.timeOffset !== undefined &&
              p.timeOffset !== null
                ? p.timeOffset
                : defaultOffset;
            return {
              ...p,
              start: parseEPGDate(p.start, offset),
              stop: parseEPGDate(p.stop, offset),
            };
          });
          setMobileProgLru(ck, {
            parsed,
            dates: buildDayDatesFromProgrammes(parsed),
          });
        })
        .catch(() => {});
    }
  }, 180);
}

async function loadActiveChannelProgrammes(options = {}) {
  const gen = ++mobileEpgState.progGen;
  const ch = getActiveMobileChannel();
  const requestedSourceId = state.currentSourceId;

  if (!ch || !requestedSourceId) {
    mobileEpgState.activeProgrammes = [];
    mobileEpgState.dates = [];
    renderMobileEPG();
    return;
  }

  const cacheKey = `${requestedSourceId}|${ch.id}`;
  const cached = getMobileProgLru(cacheKey);
  const statusEl = document.getElementById("status");
  if (!cached && statusEl) statusEl.textContent = t("status_loading");

  try {
    let parsed;
    let dates;
    if (cached) {
      parsed = cached.parsed;
      dates = cached.dates;
    } else {
      const rawProgs = await invoke("get_channel_programmes", {
        sourceId: requestedSourceId,
        channelId: ch.id,
        dateStr: null,
      });
      if (
        gen !== mobileEpgState.progGen ||
        state.currentSourceId !== requestedSourceId ||
        mobileEpgState.activeChannelId !== ch.id
      ) {
        return;
      }

      const currentSrcObj = state.sources.find((s) => s.id === requestedSourceId);
      const defaultOffset = currentSrcObj ? currentSrcObj.timeOffset || 0 : 0;

      parsed = (rawProgs || []).map((p) => {
        const offset =
          requestedSourceId === "__ALL_FAVORITES__" &&
          p.timeOffset !== undefined &&
          p.timeOffset !== null
            ? p.timeOffset
            : defaultOffset;
        return {
          ...p,
          start: parseEPGDate(p.start, offset),
          stop: parseEPGDate(p.stop, offset),
        };
      });
      dates = buildDayDatesFromProgrammes(parsed);
      setMobileProgLru(cacheKey, { parsed, dates });
    }

    mobileEpgState.activeProgrammes = parsed;
    mobileEpgState.dates = dates;
    state.epgData = {
      channels: mobileEpgState.channels,
      rawChannels: mobileEpgState.channels,
      programmes: parsed,
      dates,
    };

    if (statusEl) statusEl.textContent = t("status_ready");
    setupDateSelector(options.targetDateStr || state.selectedDateStr || null);
    syncMobileDateSelectFromDesktop();
    renderMobileEPG();

    if (!options.skipScrollToNow && !mobileEpgState.searchQuery) {
      scrollMobileToNow();
    }

    prepareCalendarMatchesForEpg().catch(() => {});
    scheduleMobileAdjacentPrefetch(requestedSourceId, ch.id);
  } catch (err) {
    if (gen !== mobileEpgState.progGen) return;
    console.error("[MobileEPG] loadActiveChannelProgrammes hiba:", err);
    if (statusEl) statusEl.textContent = t("status_error");
  }
}

export async function fetchMobileEPG(options = {}) {
  const gen = ++mobileEpgState.fetchGen;
  const requestedSourceId = state.currentSourceId;

  if (!requestedSourceId) {
    mobileEpgState.channels = [];
    mobileEpgState.activeChannelId = null;
    mobileEpgState.activeProgrammes = [];
    updateMobileChannelBar();
    renderEmptySourcesState();
    return;
  }

  updateAllFavBtnState();
  const statusEl = document.getElementById("status");
  if (statusEl) statusEl.textContent = t("status_loading");

  try {
    let channels = await invoke("get_source_channels_with_now", {
      sourceId: requestedSourceId,
    });
    if (gen !== mobileEpgState.fetchGen || state.currentSourceId !== requestedSourceId) {
      return;
    }

    if (requestedSourceId === "__ALL_FAVORITES__") {
      if (!channels || channels.length === 0) {
        mobileEpgState.channels = [];
        mobileEpgState.activeChannelId = null;
        state.epgData = { channels: [], rawChannels: [], programmes: [], dates: [] };
        if (statusEl) statusEl.textContent = t("status_ready");
        updateMobileChannelBar();
        renderEmptyFavoritesState();
        return;
      }
    } else if (!channels || channels.length === 0) {
      const ok = await downloadSource(requestedSourceId, { skipFetch: true });
      if (gen !== mobileEpgState.fetchGen || state.currentSourceId !== requestedSourceId) {
        return;
      }
      if (ok) {
        channels = await invoke("get_source_channels_with_now", {
          sourceId: requestedSourceId,
        });
        if (gen !== mobileEpgState.fetchGen || state.currentSourceId !== requestedSourceId) {
          return;
        }
      }
    }

    mobileEpgState.channels = Array.isArray(channels) ? channels : [];
    const visible = getVisibleChannels();
    if (visible.length === 0) {
      mobileEpgState.activeChannelId = null;
      mobileEpgState.activeProgrammes = [];
      state.epgData = {
        channels: mobileEpgState.channels,
        rawChannels: mobileEpgState.channels,
        programmes: [],
        dates: [],
      };
      updateMobileChannelBar();
      if (requestedSourceId === "__ALL_FAVORITES__") {
        renderEmptyFavoritesState();
      } else {
        renderEmptySourcesState();
      }
      if (statusEl) statusEl.textContent = t("status_ready");
      return;
    }

    mobileEpgState.activeChannelId = resolveInitialMobileChannelId(
      visible,
      options.targetChannelId || null,
    );
    if (
      state.activeSingleChannelId &&
      !visible.some((c) => c.id === state.activeSingleChannelId)
    ) {
      state.activeSingleChannelId = null;
    }
    updateMobileChannelBar();

    await loadActiveChannelProgrammes({
      targetDateStr: options.targetDateStr,
      skipScrollToNow: options.skipScrollToNow,
    });
  } catch (err) {
    if (gen !== mobileEpgState.fetchGen) return;
    console.error("[MobileEPG] fetchMobileEPG hiba:", err);
    if (statusEl) statusEl.textContent = t("status_error");
  }
}

export async function selectMobileChannel(channelId, options = {}) {
  if (!channelId) return;
  const visible = getVisibleChannels();
  if (!visible.some((c) => c.id === channelId)) return;

  resetMobileChromeVisibility();
  mobileEpgState.activeChannelId = channelId;
  if (state.activeSingleChannelId) {
    state.activeSingleChannelId = channelId;
  }
  persistMobileLastChannel(channelId);
  updateMobileChannelBar();
  await loadActiveChannelProgrammes(options);
}

export async function switchMobileChannel(delta) {
  const visible = getVisibleChannels();
  if (visible.length <= 1) return;
  const currentIdx = visible.findIndex(
    (c) => c.id === mobileEpgState.activeChannelId,
  );
  const startIdx = currentIdx >= 0 ? currentIdx : 0;
  const nextIdx = (startIdx + delta + visible.length) % visible.length;
  const dir = delta >= 0 ? 1 : -1;

  const stage = document.getElementById("mobileEpgStage");
  if (stage) {
    const outClass = dir > 0 ? "is-sliding-out-left" : "is-sliding-out-right";
    stage.classList.remove(
      "is-dragging-x",
      "is-sliding-out-left",
      "is-sliding-out-right",
      "is-sliding-in-left",
      "is-sliding-in-right",
    );
    stage.style.transform = "";
    stage.style.opacity = "";
    stage.classList.add(outClass);
    await new Promise((r) => setTimeout(r, 130));
  }

  mobileEpgState.pendingSlideDir = dir;
  const pickerBtn = document.getElementById("mobileChannelPickerBtn");
  if (pickerBtn) {
    pickerBtn.classList.remove("is-channel-pulse-left", "is-channel-pulse-right");
    void pickerBtn.offsetWidth;
    pickerBtn.classList.add(dir > 0 ? "is-channel-pulse-left" : "is-channel-pulse-right");
  }

  await selectMobileChannel(visible[nextIdx].id);
}

export async function resetMobileEpgView() {
  const visible = getVisibleChannels();
  if (visible.length === 0) return;

  const todayStr = formatLocalDateStr(new Date());
  state.activeSingleChannelId = null;

  const firstId = visible[0].id;
  const isDifferentChannel = mobileEpgState.activeChannelId !== firstId;

  if (isDifferentChannel) {
    await selectMobileChannel(firstId, {
      targetDateStr: todayStr,
      skipScrollToNow: false,
    });
    return;
  }

  const desktopDate = document.getElementById("dateSelect");
  const hasToday =
    desktopDate &&
    Array.from(desktopDate.options).some((o) => o.value === todayStr);
  if (hasToday && state.selectedDateStr !== todayStr) {
    state.selectedDateStr = todayStr;
    desktopDate.value = todayStr;
    syncMobileDateSelectFromDesktop();
  }
  renderMobileEPG();
  scrollMobileToNow();
}

export function openMobileChannelPicker() {
  const visible = getVisibleChannels();
  if (visible.length === 0) return;
  openMobileChannelSheet({
    channels: visible,
    activeChannelId: mobileEpgState.activeChannelId,
    onSelect: (chId) => selectMobileChannel(chId),
  });
}

function buildDayTimelineElement(channel, dayStr, dayProgs, { showNowLine = true } = {}) {
  const minuteHeight = getMobileMinuteHeight();
  const dayStart = new Date(dayStr + "T00:00:00");
  const dayEnd = new Date(dayStart);
  dayEnd.setDate(dayEnd.getDate() + 1);
  const totalMinutes = Math.max(60, Math.round((dayEnd.getTime() - dayStart.getTime()) / 60000));
  const now = new Date();
  const todayStr = formatLocalDateStr(now);
  const isToday = dayStr === todayStr;

  const timeline = document.createElement("div");
  timeline.className = "mobile-timeline";

  const gutter = document.createElement("div");
  gutter.className = "mobile-time-gutter";
  gutter.style.height = `${totalMinutes * minuteHeight}px`;

  const stepMin = state.currentStepMin || 20;
  const slotHeight = stepMin * minuteHeight;
  const gutterFrag = document.createDocumentFragment();
  for (let min = 0; min < totalMinutes; min += stepMin) {
    const slotDate = new Date(dayStart.getTime() + min * 60000);
    const h = slotDate.getHours();
    const m = slotDate.getMinutes();
    const slot = document.createElement("div");
    slot.className = `mobile-time-slot${m === 0 ? " full-hour" : ""}`;
    slot.style.height = `${slotHeight}px`;
    slot.textContent = `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}`;
    gutterFrag.appendChild(slot);
  }
  gutter.appendChild(gutterFrag);

  const progsCol = document.createElement("div");
  progsCol.className = "mobile-progs-col";
  progsCol.style.height = `${totalMinutes * minuteHeight}px`;

  const cardsFrag = document.createDocumentFragment();
  let actualEl = null;

  dayProgs.forEach((prog) => {
    const { startDiffMin, durationMin } = computeProgrammeSpanMinutes(
      prog.start,
      prog.stop,
      dayStart,
      totalMinutes,
    );
    if (durationMin <= 0) return;

    const topPx = startDiffMin * minuteHeight;
    const heightPx = Math.max(28, durationMin * minuteHeight - 2);
    const isCompact = heightPx < 48;
    const isVeryTall = heightPx >= 96;

    const isFav = isProgrammeFavorite(prog.title, prog.favKey);
    const isTrakt = !!prog.isTraktWatchlist;
    const progSourceId = channel?.sourceId || state.currentSourceId;
    const progChannelId = channel?.id || prog.channel;
    const epgKey = buildCalendarEpgKey(progSourceId, progChannelId, prog.start);
    const isGoogleCal = isOnGoogleCalendar(epgKey);
    const isActual = prog.start <= now && prog.stop > now;
    let jf = mobileEpgState.jumpFlashTarget;
    if (jf && jf.expiresAt && Date.now() >= jf.expiresAt) {
      clearMobileJumpFlash();
      jf = null;
    }
    const isJumpFlash =
      !!jf &&
      jf.sourceId === progSourceId &&
      jf.channelId === progChannelId &&
      jf.title === prog.title &&
      jf.startMs === prog.start.getTime();

    const startStr = prog.start.toTimeString().substring(0, 5);
    const stopStr = prog.stop.toTimeString().substring(0, 5);

    const card = document.createElement("div");
    card.className = `mobile-prog-card${isFav ? " is-favorite" : ""}${isTrakt ? " is-trakt" : ""}${isActual ? " current" : ""}${isCompact ? " mobile-prog-card--compact" : ""}${isVeryTall ? " mobile-prog-card--tall" : ""}${isJumpFlash ? " trakt-jump-flash" : ""}`;
    card.style.top = `${topPx}px`;
    card.style.height = `${heightPx}px`;

    card._mobileProgData = {
      prog,
      channel,
      progSourceId,
      progChannelId,
      epgKey,
      isFav,
      isGoogleCal,
      startStr,
      stopStr,
    };

    const badgesHtml =
      isGoogleCal || isTrakt
        ? `${isGoogleCal ? `<span class="google-cal-epg-badge" title="${escapeHtml(t("google_calendar_epg_tooltip"))}">${getGoogleCalendarIconSvg(now.getDate(), 12)}</span>` : ""}${isTrakt ? `<span class="trakt-epg-badge" title="${escapeHtml(t("trakt_on_watchlist_tooltip"))}">${iconHtml("trakt-epg-badge", 12)}</span>` : ""}`
        : "";

    card.innerHTML = `
      <div class="mobile-prog-header">
        <span class="start-badge">${startStr}</span>
        <span class="mobile-prog-title">${escapeHtml(prog.title)}</span>
        <div class="mobile-prog-actions">
          ${badgesHtml}
          <button type="button" class="mobile-prog-fav-btn ${isFav ? "active" : ""}" aria-label="${escapeHtml(t("favorites_btn"))}">
            ${iconHtml(isFav ? "star-filled" : "star", 15)}
          </button>
        </div>
      </div>
      ${!isCompact && prog.desc ? `<div class="mobile-prog-desc">${escapeHtml(prog.desc)}</div>` : ""}
    `;

    if (isActual && !actualEl) actualEl = card;
    cardsFrag.appendChild(card);
  });

  progsCol.appendChild(cardsFrag);

  if (showNowLine && isToday) {
    const nowMin = Math.max(0, (now.getTime() - dayStart.getTime()) / 60000);
    const nowLine = document.createElement("div");
    nowLine.id = "mobileNowLine";
    nowLine.className = "mobile-now-line";
    nowLine.dataset.dayStr = dayStr;
    nowLine.style.top = `${nowMin * minuteHeight}px`;
    progsCol.appendChild(nowLine);
  }

  timeline.appendChild(gutter);
  timeline.appendChild(progsCol);
  return { timeline, actualEl };
}

function getProgrammesForDay(progs, dayStr) {
  const dayStart = new Date(dayStr + "T00:00:00");
  const dayEnd = new Date(dayStart);
  dayEnd.setDate(dayEnd.getDate() + 1);
  return progs.filter(
    (p) =>
      p.start &&
      p.stop &&
      !isNaN(p.start.getTime()) &&
      !isNaN(p.stop.getTime()) &&
      p.stop > dayStart &&
      p.start < dayEnd,
  );
}

export async function runMobileSearch(query) {
  const trimmed = (query || "").trim();
  mobileEpgState.searchQuery = trimmed;
  updateMobileChannelBar();

  if (!trimmed) {
    mobileEpgState.searchHits = null;
    renderMobileEPG();
    return;
  }

  const seq = ++mobileEpgState.searchGen;
  const stage = document.getElementById("mobileEpgStage");
  if (stage) {
    stage.innerHTML = `<div class="mobile-stage-status"><span class="spinner-small"></span> ${escapeHtml(t("status_loading"))}</div>`;
  }

  try {
    const hits = await invoke("search_epg_programmes", {
      sourceId: state.currentSourceId,
      query: trimmed,
      dateStr: state.activeSingleChannelId ? null : (state.selectedDateStr || null),
      limit: 150,
    });
    if (seq !== mobileEpgState.searchGen || mobileEpgState.searchQuery !== trimmed) {
      return;
    }
    mobileEpgState.searchHits = Array.isArray(hits) ? hits : [];
    renderMobileSearchResults();
  } catch (err) {
    if (seq !== mobileEpgState.searchGen) return;
    console.error("[MobileEPG] search_epg_programmes hiba:", err);
    if (stage) {
      stage.innerHTML = `<div class="mobile-stage-status">${escapeHtml(t("status_error"))}</div>`;
    }
  }
}

function renderMobileSearchResults() {
  const stage = document.getElementById("mobileEpgStage");
  if (!stage) return;

  const hits = mobileEpgState.searchHits || [];
  stage.innerHTML = "";

  const summary = document.createElement("div");
  summary.className = "mobile-search-summary";
  summary.textContent = t("mobile_search_results_count", { count: hits.length });
  stage.appendChild(summary);

  if (hits.length === 0) {
    const empty = document.createElement("div");
    empty.className = "mobile-stage-status";
    empty.textContent = t("mobile_search_no_results");
    stage.appendChild(empty);
    return;
  }

  const frag = document.createDocumentFragment();
  const isAllFav = state.currentSourceId === "__ALL_FAVORITES__";

  hits.forEach((hit) => {
    const startDate = parseEPGDate(hit.start, hit.timeOffset || 0);
    const stopDate = parseEPGDate(hit.stop, hit.timeOffset || 0);
    const startStr = startDate.toTimeString().substring(0, 5);
    const stopStr = stopDate.toTimeString().substring(0, 5);
    const dateShort = `${String(startDate.getMonth() + 1).padStart(2, "0")}.${String(startDate.getDate()).padStart(2, "0")}.`;
    const isFav = isProgrammeFavorite(hit.title, hit.favKey);

    const card = document.createElement("div");
    card.className = `mobile-search-card${isFav ? " is-favorite" : ""}`;

    const chObj =
      mobileEpgState.channels.find((c) => c.id === hit.channelId) || {
        id: hit.channelId,
        name: hit.channelName,
        sourceId: hit.sourceId,
        sourceName: hit.sourceName,
        cachedIcon: hit.channelIcon,
      };

    card._mobileSearchData = {
      hit,
      chObj,
      startDate,
      stopDate,
      startStr,
      stopStr,
    };

    card.innerHTML = `
      <div class="mobile-search-card-meta">
        <span class="mobile-search-ch-logo"></span>
        <span class="mobile-search-ch-name">${escapeHtml(hit.channelName)}</span>
        ${isAllFav && hit.sourceName ? `<span class="mobile-source-pill">${escapeHtml(hit.sourceName)}</span>` : ""}
        <span class="start-badge">${dateShort} ${startStr}–${stopStr}</span>
      </div>
      <div class="mobile-search-card-body">
        <div class="mobile-search-card-title">${escapeHtml(hit.title)}</div>
        <div class="mobile-search-card-actions">
          <button type="button" class="mobile-search-jump-btn" title="${escapeHtml(t("mobile_jump_to_channel"))}">
            ${iconHtml("arrow-right", 16)}
          </button>
        </div>
      </div>
      ${hit.desc ? `<div class="mobile-prog-desc">${escapeHtml(hit.desc)}</div>` : ""}
    `;

    const logoBox = card.querySelector(".mobile-search-ch-logo");
    if (logoBox && hit.channelIcon) {
      appendSafeImage(logoBox, hit.channelIcon, {
        className: "mobile-search-ch-img",
      });
    } else if (logoBox) {
      logoBox.innerHTML = iconHtml("device-tv", 14);
    }

    frag.appendChild(card);
  });

  stage.appendChild(frag);
}

function ensureMobileStageDelegation(stage) {
  if (!stage || stage._mobileDelegationAttached) return;
  stage._mobileDelegationAttached = true;
  stage.addEventListener("click", (e) => {
    const favBtn = e.target.closest(".mobile-prog-fav-btn");
    if (favBtn) {
      const card = favBtn.closest(".mobile-prog-card");
      const md = card?._mobileProgData;
      if (md?.prog) {
        e.stopPropagation();
        toggleFavorite(md.prog.title, md.prog.favKey || null);
      }
      return;
    }

    const progCard = e.target.closest(".mobile-prog-card");
    if (progCard && progCard._mobileProgData) {
      if (progCard.classList.contains("trakt-jump-flash")) {
        e.stopPropagation();
        clearMobileJumpFlash();
        return;
      }
      const { prog, channel, progSourceId, progChannelId, startStr, stopStr } =
        progCard._mobileProgData;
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
      return;
    }

    const jumpBtn = e.target.closest(".mobile-search-jump-btn");
    if (jumpBtn) {
      const sCard = jumpBtn.closest(".mobile-search-card");
      const sd = sCard?._mobileSearchData;
      if (sd?.hit) {
        e.stopPropagation();
        jumpMobileToEpgAiring({
          sourceId: state.currentSourceId,
          channelId: sd.hit.channelId,
          start: sd.hit.start,
          timeOffset: sd.hit.timeOffset || 0,
          title: sd.hit.title,
          channelName: sd.hit.channelName,
          sourceName: sd.hit.sourceName,
        });
      }
      return;
    }

    const searchCard = e.target.closest(".mobile-search-card");
    if (searchCard && searchCard._mobileSearchData) {
      const { hit, chObj, startDate, stopDate, startStr, stopStr } =
        searchCard._mobileSearchData;
      openModal(hit.title, `${startStr} - ${stopStr}`, hit.desc, chObj, {
        descTruncated: !!hit.descTruncated,
        favKey: hit.favKey || null,
        progMeta: {
          id: hit.id ?? null,
          sourceId: hit.sourceId,
          channelId: hit.channelId,
          startTs: hit.startTs ?? Math.floor(startDate.getTime() / 1000),
        },
        airing: {
          sourceId: hit.sourceId,
          channelId: hit.channelId,
          startDate,
          stopDate,
          channelName: hit.channelName,
          sourceName: hit.sourceName,
        },
      });
    }
  });
}

export function refreshMobileFavoriteStates(title = null, favKey = null) {
  const stage = document.getElementById("mobileEpgStage");
  if (!stage) return;
  const cards = stage.querySelectorAll(".mobile-prog-card");
  for (const card of cards) {
    const md = card._mobileProgData;
    if (!md?.prog) continue;
    if (
      title &&
      md.prog.title !== title &&
      (!favKey || md.prog.favKey !== favKey)
    ) {
      continue;
    }
    const isFav = isProgrammeFavorite(md.prog.title, md.prog.favKey);
    if (md.isFav === isFav) continue;
    md.isFav = isFav;
    card.classList.toggle("is-favorite", isFav);
    const btn = card.querySelector(".mobile-prog-fav-btn");
    if (btn) {
      btn.classList.toggle("active", isFav);
      btn.innerHTML = iconHtml(isFav ? "star-filled" : "star", 15);
    }
  }
}

export function refreshMobileCalendarBadge(epgKey, added) {
  if (!epgKey) return;
  const stage = document.getElementById("mobileEpgStage");
  if (!stage) return;
  const cards = stage.querySelectorAll(".mobile-prog-card");
  for (const card of cards) {
    const md = card._mobileProgData;
    if (!md || md.epgKey !== epgKey) continue;
    md.isGoogleCal = !!added;
    const actions = card.querySelector(".mobile-prog-actions");
    if (!actions) continue;
    const existing = actions.querySelector(".google-cal-epg-badge");
    if (added && !existing) {
      const span = document.createElement("span");
      span.className = "google-cal-epg-badge";
      span.title = t("google_calendar_epg_tooltip");
      span.innerHTML = getGoogleCalendarIconSvg(new Date().getDate(), 12);
      actions.prepend(span);
    } else if (!added && existing) {
      existing.remove();
    }
  }
}

export function renderMobileEPG() {
  const stage = document.getElementById("mobileEpgStage");
  if (!stage) return;
  ensureMobileStageDelegation(stage);

  updateMobileChannelBar();

  if (mobileEpgState.searchQuery) {
    if (mobileEpgState.searchHits) {
      renderMobileSearchResults();
    } else {
      runMobileSearch(mobileEpgState.searchQuery);
    }
    return;
  }

  const channel = getActiveMobileChannel();
  if (!channel) {
    return;
  }

  stage.innerHTML = "";

  const applyPendingSlideIn = () => {
    if (!mobileEpgState.pendingSlideDir) return;
    const dir = mobileEpgState.pendingSlideDir;
    mobileEpgState.pendingSlideDir = 0;
    stage.classList.remove(
      "is-sliding-out-left",
      "is-sliding-out-right",
      "is-sliding-in-left",
      "is-sliding-in-right",
    );
    const inClass = dir > 0 ? "is-sliding-in-left" : "is-sliding-in-right";
    void stage.offsetWidth;
    stage.classList.add(inClass);
    const onEnd = () => {
      stage.classList.remove(inClass);
      stage.removeEventListener("animationend", onEnd);
    };
    stage.addEventListener("animationend", onEnd);
  };

  // Multi-day single-channel view
  if (state.activeSingleChannelId === channel.id) {
    const dates = mobileEpgState.dates;
    if (!dates || dates.length === 0) {
      stage.innerHTML = `<div class="mobile-stage-status">${escapeHtml(t("mobile_no_programmes_day"))}</div>`;
      applyPendingSlideIn();
      return;
    }

    const frag = document.createDocumentFragment();
    dates.forEach((dayStr) => {
      const dayProgs = getProgrammesForDay(mobileEpgState.activeProgrammes, dayStr);
      if (dayProgs.length === 0) return;

      const info = formatDayHeader(dayStr);
      const daySection = document.createElement("section");
      daySection.className = "mobile-day-section";
      daySection.dataset.dateStr = dayStr;

      const header = document.createElement("div");
      header.className = `mobile-day-sticky-header${info.isToday ? " is-today" : ""}`;
      header.innerHTML = `<span class="mobile-day-name">${escapeHtml(info.dayLabel)}</span><span class="mobile-day-date">${escapeHtml(info.fullDateStr)}</span>`;
      daySection.appendChild(header);

      const { timeline } = buildDayTimelineElement(channel, dayStr, dayProgs, {
        showNowLine: info.isToday,
      });
      daySection.appendChild(timeline);
      frag.appendChild(daySection);
    });
    stage.appendChild(frag);
    applyPendingSlideIn();
    return;
  }

  // Single-day 1-column view
  const dayStr = state.selectedDateStr || mobileEpgState.dates[0];
  if (!dayStr) {
    stage.innerHTML = `<div class="mobile-stage-status">${escapeHtml(t("mobile_no_programmes_day"))}</div>`;
    applyPendingSlideIn();
    return;
  }

  const dayProgs = getProgrammesForDay(mobileEpgState.activeProgrammes, dayStr);
  if (dayProgs.length === 0) {
    stage.innerHTML = `<div class="mobile-stage-status">${escapeHtml(t("mobile_no_programmes_day"))}</div>`;
    applyPendingSlideIn();
    return;
  }

  const { timeline } = buildDayTimelineElement(channel, dayStr, dayProgs, {
    showNowLine: true,
  });
  stage.appendChild(timeline);
  applyPendingSlideIn();
}

export function renderMobileNowLine() {
  const line = document.getElementById("mobileNowLine");
  if (!line) return;
  const now = new Date();
  const dayStr = line.dataset.dayStr || formatLocalDateStr(now);
  const dayStart = new Date(`${dayStr}T00:00:00`);
  const nowMin = Math.max(0, (now.getTime() - dayStart.getTime()) / 60000);
  line.style.top = `${nowMin * getMobileMinuteHeight()}px`;
}

export function getMobileVisibleMinuteOfDay() {
  const stage = document.getElementById("mobileEpgStage");
  if (!stage || mobileEpgState.searchQuery) return null;
  const mh = getMobileMinuteHeight();
  const topOffset = stage.scrollTop + Math.round((stage.clientHeight || 0) * 0.25);
  return Math.max(0, Math.min(1439, topOffset / mh));
}

export function scrollMobileToMinuteOfDay(minute) {
  const stage = document.getElementById("mobileEpgStage");
  if (!stage || mobileEpgState.searchQuery || !Number.isFinite(minute)) return;
  const mh = getMobileMinuteHeight();
  requestAnimationFrame(() => {
    const targetPx = Math.max(0, minute * mh - Math.round((stage.clientHeight || 0) * 0.25));
    stage.scrollTop = targetPx;
  });
}

export function scrollMobileToNow() {
  const stage = document.getElementById("mobileEpgStage");
  if (!stage || mobileEpgState.searchQuery) return;

  requestAnimationFrame(() => {
    const nowLine = document.getElementById("mobileNowLine");
    if (nowLine) {
      const stageRect = stage.getBoundingClientRect();
      const lineRect = nowLine.getBoundingClientRect();
      const offsetTop = lineRect.top - stageRect.top + stage.scrollTop;
      stage.scrollTop = Math.max(0, offsetTop - Math.round(stage.clientHeight * 0.28));
      return;
    }

    const now = new Date();
    const dayStart = new Date(`${formatLocalDateStr(now)}T00:00:00`);
    const nowMin = Math.max(0, (now.getTime() - dayStart.getTime()) / 60000);
    const minuteHeight = getMobileMinuteHeight();
    stage.scrollTop = Math.max(
      0,
      nowMin * minuteHeight - Math.round(stage.clientHeight * 0.28),
    );
  });
}

export async function jumpMobileToEpgAiring(airing) {
  if (!airing || !airing.sourceId || !airing.channelId) return;

  const jumpOverlay = document.getElementById("epgJumpOverlay");
  const jumpOverlayText = document.getElementById("epgJumpOverlayText");
  if (jumpOverlayText) {
    const details = [airing.channelName, airing.sourceName]
      .filter(Boolean)
      .join(" · ");
    jumpOverlayText.textContent = details
      ? `${t("trakt_jumping_to_epg")} (${details})`
      : t("trakt_jumping_to_epg");
  }
  jumpOverlay?.classList.remove("u-hidden");

  await new Promise((resolve) => requestAnimationFrame(resolve));

  try {
    clearMobileJumpFlash();

    const startDate = airing.startTs
      ? new Date(airing.startTs * 1000)
      : parseEPGDate(airing.start, airing.timeOffset || 0);
    const targetDateStr = formatLocalDateStr(startDate);
    const startMin = startDate.getHours() * 60 + startDate.getMinutes();

    hidePosterZoom();
    closeFixOverlay();
    detachFromModal();
    detachGoogleCalendarFromModal();
    document.getElementById("modalOverlay")?.classList.remove("active");
    document.getElementById("favoritesModalOverlay")?.classList.remove("active");
    document.getElementById("settingsOverlay")?.classList.remove("active");

    if (isTraktMode()) {
      exitTraktMode({ skipRender: true });
    }

    state.activeSingleChannelId = null;
    mobileEpgState.searchQuery = "";
    mobileEpgState.searchHits = null;
    const mobileSearchInput = document.getElementById("mobileSearchInput");
    if (mobileSearchInput) mobileSearchInput.value = "";
    document.getElementById("mobileSearchRow")?.classList.add("u-hidden");
    syncMobileBottomBarVisibility();

    const targetChannelId =
      airing.channelId.includes("::") || state.currentSourceId !== "__ALL_FAVORITES__"
        ? airing.channelId
        : `${airing.sourceId}::${airing.channelId}`;

    if (state.currentSourceId !== airing.sourceId) {
      state.currentSourceId = airing.sourceId;
      const sourceSelect = document.getElementById("sourceSelect");
      if (sourceSelect) sourceSelect.value = state.currentSourceId;
      const mobileSourceSelect = document.getElementById("mobileSourceSelect");
      if (mobileSourceSelect) mobileSourceSelect.value = state.currentSourceId;
      updateAllFavBtnState();
      invoke("set_setting", {
        key: "current_source_id",
        value: state.currentSourceId,
      }).catch(() => {});
      await fetchMobileEPG({
        targetChannelId,
        targetDateStr,
        skipScrollToNow: true,
      });
    } else {
      state.selectedDateStr = targetDateStr;
      await selectMobileChannel(targetChannelId, {
        targetDateStr,
        skipScrollToNow: true,
      });
    }

    const stage = document.getElementById("mobileEpgStage");
    if (stage) {
      const cards = Array.from(stage.querySelectorAll(".mobile-prog-card"));
      let targetCard = null;
      let bestDiff = Infinity;
      for (const cardEl of cards) {
        const md = cardEl._mobileProgData;
        if (!md?.prog) continue;
        if (md.prog.title === airing.title) {
          const diff = Math.abs(md.prog.start.getTime() - startDate.getTime());
          if (diff < bestDiff) {
            bestDiff = diff;
            targetCard = cardEl;
          }
        }
      }
      if (targetCard) {
        const md = targetCard._mobileProgData;
        if (md?.prog) {
          setMobileJumpFlash({
            sourceId: md.progSourceId,
            channelId: md.progChannelId,
            title: md.prog.title,
            startMs: md.prog.start.getTime(),
          });
        }
        targetCard.classList.remove("trakt-jump-flash");
        void targetCard.offsetWidth;
        targetCard.classList.add("trakt-jump-flash");
      }
      requestAnimationFrame(() => {
        stage.scrollTop = Math.max(
          0,
          (targetCard ? targetCard.offsetTop : startMin * getMobileMinuteHeight()) -
            Math.round(stage.clientHeight * 0.25),
        );
      });
    }
  } finally {
    jumpOverlay?.classList.add("u-hidden");
  }
}

export async function toggleActiveChannelFavorite() {
  const ch = getActiveMobileChannel();
  if (!ch) return;
  if (ch.isFavorite) {
    const confirmed = await showConfirm(
      t("confirm_remove_fav_channel_title"),
      t("confirm_remove_fav_channel_msg", { channel: ch.name || "" }),
    );
    if (!confirmed) return;
  }
  const targetSrc = ch.sourceId || state.currentSourceId;
  const targetChId = ch.id.includes("::")
    ? ch.id.split("::").slice(1).join("::")
    : ch.id;
  try {
    const newFav = await invoke("toggle_channel_favorite", {
      sourceId: targetSrc,
      channelId: targetChId,
    });
    ch.isFavorite = newFav;
    if (state.currentSourceId === "__ALL_FAVORITES__" && !newFav) {
      mobileEpgState.channels = mobileEpgState.channels.filter((c) => c.id !== ch.id);
      const visible = getVisibleChannels();
      if (visible.length === 0) {
        mobileEpgState.activeChannelId = null;
        updateMobileChannelBar();
        renderEmptyFavoritesState();
        return;
      }
      mobileEpgState.activeChannelId = visible[0].id;
      updateMobileChannelBar();
      await loadActiveChannelProgrammes();
      return;
    }
    updateMobileChannelBar();
  } catch (err) {
    console.error("[MobileEPG] toggle_channel_favorite hiba:", err);
  }
}

export async function editActiveChannel() {
  const ch = getActiveMobileChannel();
  if (!ch) return;
  const result = await openChannelEditModal(ch);
  if (!result) return;

  const targetSrc = ch.sourceId || state.currentSourceId;
  const targetChId = ch.id.includes("::")
    ? ch.id.split("::").slice(1).join("::")
    : ch.id;

  try {
    if (result.action === "reset") {
      await invoke("rename_channel", {
        sourceId: targetSrc,
        channelId: targetChId,
        name: "",
      });
      ch.customName = null;
      ch.name = ch.originalName || ch.name;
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
      ch.customName = result.name || null;
      ch.name = result.name || ch.originalName || ch.name;
      ch.customIcon = savedLogo || null;
      ch.cachedIcon = null;
      ch.iconFailed = false;
      if (savedLogo) {
        invoke("cache_logo", { url: savedLogo })
          .then((dataUri) => {
            ch.cachedIcon = dataUri;
            ch.iconFailed = false;
            updateMobileChannelBar();
          })
          .catch(() => {
            ch.iconFailed = true;
          });
      }
    }
    invalidateEpgSourceCache(targetSrc);
    updateMobileChannelBar();
  } catch (err) {
    await showAlert(t("alert_error_title"), formatBackendError(err));
  }
}

export function bindMobileEpgGestures() {
  if (mobileEpgState.swipeBound) return;
  mobileEpgState.swipeBound = true;

  const stageEl = document.getElementById("mobileEpgStage");

  const resetStageDrag = (animateBack = true) => {
    if (!stageEl) return;
    stageEl.classList.remove("is-dragging-x");
    if (animateBack && (stageEl.style.transform || stageEl.style.opacity)) {
      stageEl.style.transition =
        "transform 0.2s cubic-bezier(0.22, 1, 0.36, 1), opacity 0.2s ease";
      stageEl.style.transform = "";
      stageEl.style.opacity = "";
      setTimeout(() => {
        if (stageEl) stageEl.style.transition = "";
      }, 220);
    } else {
      stageEl.style.transition = "";
      stageEl.style.transform = "";
      stageEl.style.opacity = "";
    }
  };

  const attachSwipe = (el, withVisualDrag = false) => {
    if (!el) return;
    let startX = 0;
    let startY = 0;
    let startTime = 0;
    let axisLock = null; // "x" | "y" | null

    el.addEventListener(
      "touchstart",
      (e) => {
        if (!e.touches || e.touches.length !== 1) return;
        startX = e.touches[0].clientX;
        startY = e.touches[0].clientY;
        startTime = Date.now();
        axisLock = null;
      },
      { passive: true },
    );

    if (withVisualDrag && stageEl) {
      let dragRafId = null;
      let latestDx = 0;

      const cancelPendingDragRaf = () => {
        if (dragRafId !== null) {
          cancelAnimationFrame(dragRafId);
          dragRafId = null;
        }
      };

      el.addEventListener(
        "touchmove",
        (e) => {
          if (!e.touches || e.touches.length !== 1) return;
          if (mobileEpgState.searchQuery || getVisibleChannels().length <= 1) return;
          const dx = e.touches[0].clientX - startX;
          const dy = e.touches[0].clientY - startY;
          if (axisLock === null && (Math.abs(dx) > 12 || Math.abs(dy) > 12)) {
            axisLock = Math.abs(dx) > Math.abs(dy) * 1.35 ? "x" : "y";
          }
          if (axisLock === "x") {
            latestDx = dx;
            if (dragRafId === null) {
              dragRafId = requestAnimationFrame(() => {
                dragRafId = null;
                if (axisLock !== "x") return;
                stageEl.classList.add("is-dragging-x");
                stageEl.style.transition = "none";
                const clamped = Math.max(-130, Math.min(130, latestDx * 0.45));
                const fade = Math.max(0.62, 1 - Math.abs(latestDx) / 420);
                stageEl.style.transform = `translate3d(${clamped}px, 0, 0)`;
                stageEl.style.opacity = String(fade);
              });
            }
          }
        },
        { passive: true },
      );

      el.addEventListener(
        "touchcancel",
        () => {
          cancelPendingDragRaf();
          axisLock = null;
          resetStageDrag(true);
        },
        { passive: true },
      );

      el.addEventListener(
        "touchend",
        () => {
          cancelPendingDragRaf();
        },
        { passive: true, capture: true },
      );
    }

    el.addEventListener(
      "touchend",
      (e) => {
        if (!e.changedTouches || e.changedTouches.length !== 1) {
          if (withVisualDrag) resetStageDrag(true);
          return;
        }
        if (mobileEpgState.searchQuery) {
          if (withVisualDrag) resetStageDrag(false);
          return;
        }
        const dx = e.changedTouches[0].clientX - startX;
        const dy = e.changedTouches[0].clientY - startY;
        const dt = Date.now() - startTime;
        const triggered =
          dt < 550 && Math.abs(dx) > 64 && Math.abs(dx) > Math.abs(dy) * 1.6;
        axisLock = null;
        if (triggered) {
          if (withVisualDrag) resetStageDrag(false);
          switchMobileChannel(dx < 0 ? 1 : -1);
        } else if (withVisualDrag) {
          resetStageDrag(true);
        }
      },
      { passive: true },
    );
  };

  attachSwipe(document.getElementById("mobileChannelBar"), false);
  attachSwipe(stageEl, true);

  if (!mobileEpgState.nowTimer) {
    mobileEpgState.nowTimer = setInterval(() => {
      if (typeof document !== "undefined" && document.hidden) return;
      renderMobileNowLine();
    }, 60000);
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", () => {
        if (!document.hidden && document.body.classList.contains("platform-android")) {
          renderMobileNowLine();
        }
      });
    }
  }
}

export async function refreshMobileEpgAfterWatchlistChange({ rerender = true } = {}) {
  invalidateMobileEpgCache();
  if (!state.currentSourceId || !mobileEpgState.activeChannelId) return;
  await loadActiveChannelProgrammes({ skipScrollToNow: true });
  if (rerender) {
    renderMobileEPG();
  }
}
