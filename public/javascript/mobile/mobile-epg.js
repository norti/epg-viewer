import { state, invoke } from "../application/state.js";
import { t, getCurrentLang } from "../application/i18n.js";
import {
  iconHtml,
  openChannelEditModal,
  formatDayHeader,
  updateAllFavBtnState,
  renderEmptySourcesState,
  renderEmptyFavoritesState,
  escapeHtml,
  appendSafeImage,
} from "../application/ui.js";
import { downloadSource } from "../application/sources.js";
import { toggleFavorite } from "../application/favorites.js";
import { openModal } from "../application/modal.js";
import {
  parseEPGDate,
  formatLocalDateStr,
  setupDateSelector,
} from "../application/epg.js";
import {
  prepareMatchesForEpg,
  isOnWatchlist,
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
};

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

function persistMobileLastChannel(channelId) {
  if (!state.currentSourceId || !channelId) return;
  const key = `mobile_last_channel_${state.currentSourceId}`;
  state.settings[key] = channelId;
  invoke("set_setting", { key, value: String(channelId) }).catch(() => {});
}

export function updateMobileChannelBar() {
  const bar = document.getElementById("mobileChannelBar");
  if (!bar) return;

  const visible = getVisibleChannels();
  const ch = getActiveMobileChannel();
  const isSearchMode = mobileEpgState.searchQuery.length > 0;
  const dateRow = document.getElementById("mobileDateRow");
  if (dateRow) {
    const hasDates = (mobileEpgState.dates && mobileEpgState.dates.length > 0);
    dateRow.classList.toggle(
      "u-hidden",
      !state.currentSourceId || !hasDates || !!state.activeSingleChannelId || isSearchMode,
    );
  }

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
    pickerLogo.innerHTML = "";
    const logoSrc =
      ch.cachedIcon || (ch.iconFailed ? "" : ch.customIcon || ch.icon || "");
    if (logoSrc) {
      const img = appendSafeImage(pickerLogo, logoSrc, {
        className: "mobile-channel-bar-img",
      });
      if (!img) {
        pickerLogo.innerHTML = iconHtml("device-tv", 18);
      }
    } else {
      pickerLogo.innerHTML = iconHtml("device-tv", 18);
    }
  }

  if (pickerName) pickerName.textContent = ch.name || "";
  if (pickerHint) {
    const idx = visible.findIndex((c) => c.id === ch.id);
    const pos = idx >= 0 ? `${idx + 1}/${visible.length}` : "";
    pickerHint.textContent = pos
      ? `${pos} · ${t("mobile_tap_to_switch_channel")}`
      : t("mobile_tap_to_switch_channel");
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

  const statusEl = document.getElementById("status");
  if (statusEl) statusEl.textContent = t("status_loading");

  try {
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

    const parsed = (rawProgs || []).map((p) => {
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

    mobileEpgState.activeProgrammes = parsed;
    const dates = buildDayDatesFromProgrammes(parsed);
    mobileEpgState.dates = dates;
    state.epgData = {
      channels: mobileEpgState.channels,
      rawChannels: mobileEpgState.channels,
      programmes: parsed,
      dates,
    };

    await Promise.all([
      prepareMatchesForEpg(parsed),
      prepareCalendarMatchesForEpg(),
    ]);
    if (
      gen !== mobileEpgState.progGen ||
      state.currentSourceId !== requestedSourceId
    ) {
      return;
    }

    if (statusEl) statusEl.textContent = t("status_ready");
    setupDateSelector(options.targetDateStr || state.selectedDateStr || null);
    syncMobileDateSelectFromDesktop();
    renderMobileEPG();

    if (!options.skipScrollToNow && !mobileEpgState.searchQuery) {
      scrollMobileToNow();
    }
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

    // Background-cache uncached logos for visible channels
    const uncached = visible.filter((c) => {
      if (c.iconFailed) return false;
      const logoUrl = c.customIcon || c.icon;
      return (
        logoUrl &&
        !c.cachedIcon &&
        (logoUrl.startsWith("http://") || logoUrl.startsWith("https://"))
      );
    });
    if (uncached.length > 0) {
      (async () => {
        for (let i = 0; i < uncached.length; i += 3) {
          if (gen !== mobileEpgState.fetchGen) break;
          const batch = uncached.slice(i, i + 3);
          await Promise.all(
            batch.map(async (ch) => {
              const logoUrl = ch.customIcon || ch.icon;
              try {
                const uri = await invoke("cache_logo", { url: logoUrl });
                if (gen === mobileEpgState.fetchGen) {
                  ch.cachedIcon = uri;
                  ch.iconFailed = false;
                  if (ch.id === mobileEpgState.activeChannelId) {
                    updateMobileChannelBar();
                  }
                }
              } catch (_) {
                if (gen === mobileEpgState.fetchGen) ch.iconFailed = true;
              }
            }),
          );
        }
      })();
    }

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
  await selectMobileChannel(visible[nextIdx].id);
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
  const totalMinutes = 1440;
  const dayStart = new Date(dayStr + "T00:00:00");
  const dayEnd = new Date(dayStart.getTime() + totalMinutes * 60 * 1000);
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
    const h = Math.floor(min / 60) % 24;
    const m = min % 60;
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
    const startDiffMin =
      prog.start <= dayStart
        ? 0
        : Math.max(0, prog.start.getHours() * 60 + prog.start.getMinutes());
    const endDiffMin =
      prog.stop >= dayEnd
        ? totalMinutes
        : Math.min(
            totalMinutes,
            prog.stop.getHours() * 60 + prog.stop.getMinutes(),
          );
    const durationMin = endDiffMin - startDiffMin;
    if (durationMin <= 0) return;

    const topPx = startDiffMin * minuteHeight;
    const heightPx = Math.max(28, durationMin * minuteHeight - 2);
    const isCompact = heightPx < 48;
    const isVeryTall = heightPx >= 96;

    const isFav = state.favoritesSet.has(prog.title);
    const isTrakt = isOnWatchlist(prog.title);
    const progSourceId = channel?.sourceId || state.currentSourceId;
    const progChannelId = channel?.id || prog.channel;
    const isGoogleCal = isOnGoogleCalendar(
      buildCalendarEpgKey(progSourceId, progChannelId, prog.start),
    );
    const isActual = prog.start <= now && prog.stop > now;

    const startStr = prog.start.toTimeString().substring(0, 5);
    const stopStr = prog.stop.toTimeString().substring(0, 5);

    const card = document.createElement("div");
    card.className = `mobile-prog-card${isFav ? " is-favorite" : ""}${isTrakt ? " is-trakt" : ""}${isActual ? " current" : ""}${isCompact ? " mobile-prog-card--compact" : ""}${isVeryTall ? " mobile-prog-card--tall" : ""}`;
    card.style.top = `${topPx}px`;
    card.style.height = `${heightPx}px`;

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
          <button type="button" class="mobile-prog-fav-btn ${isFav ? "active" : ""}" aria-label="Favorite">
            ${iconHtml(isFav ? "star-filled" : "star", 15)}
          </button>
        </div>
      </div>
      ${!isCompact && prog.desc ? `<div class="mobile-prog-desc">${escapeHtml(prog.desc)}</div>` : ""}
    `;

    const starBtn = card.querySelector(".mobile-prog-fav-btn");
    if (starBtn) {
      starBtn.onclick = (e) => {
        e.stopPropagation();
        toggleFavorite(prog.title);
      };
    }

    card.onclick = () => {
      const srcObj = state.sources.find((s) => s.id === progSourceId);
      openModal(prog.title, `${startStr} - ${stopStr}`, prog.desc, channel, {
        airing: {
          sourceId: progSourceId,
          channelId: progChannelId,
          startDate: prog.start,
          stopDate: prog.stop,
          channelName: channel?.name || "",
          sourceName: channel?.sourceName || srcObj?.name || "",
        },
      });
    };

    if (isActual && !actualEl) actualEl = card;
    cardsFrag.appendChild(card);
  });

  progsCol.appendChild(cardsFrag);

  if (showNowLine && isToday) {
    const nowMin = now.getHours() * 60 + now.getMinutes();
    const nowLine = document.createElement("div");
    nowLine.id = "mobileNowLine";
    nowLine.className = "mobile-now-line";
    nowLine.style.top = `${nowMin * minuteHeight}px`;
    progsCol.appendChild(nowLine);
  }

  timeline.appendChild(gutter);
  timeline.appendChild(progsCol);
  return { timeline, actualEl };
}

function getProgrammesForDay(progs, dayStr) {
  const dayStart = new Date(dayStr + "T00:00:00");
  const dayEnd = new Date(dayStart.getTime() + 1440 * 60 * 1000);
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
    const hitDateStr = formatLocalDateStr(startDate);
    const dateShort = `${String(startDate.getMonth() + 1).padStart(2, "0")}.${String(startDate.getDate()).padStart(2, "0")}.`;
    const isFav = state.favoritesSet.has(hit.title);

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

    const jumpBtn = card.querySelector(".mobile-search-jump-btn");
    if (jumpBtn) {
      jumpBtn.onclick = (e) => {
        e.stopPropagation();
        jumpMobileToEpgAiring({
          sourceId: state.currentSourceId,
          channelId: hit.channelId,
          start: hit.start,
          timeOffset: hit.timeOffset || 0,
          title: hit.title,
          channelName: hit.channelName,
          sourceName: hit.sourceName,
        });
      };
    }

    card.onclick = () => {
      openModal(hit.title, `${startStr} - ${stopStr}`, hit.desc, chObj, {
        airing: {
          sourceId: hit.sourceId,
          channelId: hit.channelId,
          startDate,
          stopDate,
          channelName: hit.channelName,
          sourceName: hit.sourceName,
        },
      });
    };

    frag.appendChild(card);
  });

  stage.appendChild(frag);
}

export function renderMobileEPG() {
  const stage = document.getElementById("mobileEpgStage");
  if (!stage) return;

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

  // Multi-day single-channel view
  if (state.activeSingleChannelId === channel.id) {
    const dates = mobileEpgState.dates;
    if (!dates || dates.length === 0) {
      stage.innerHTML = `<div class="mobile-stage-status">${escapeHtml(t("mobile_no_programmes_day"))}</div>`;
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
    return;
  }

  // Single-day 1-column view
  const dayStr = state.selectedDateStr || mobileEpgState.dates[0];
  if (!dayStr) {
    stage.innerHTML = `<div class="mobile-stage-status">${escapeHtml(t("mobile_no_programmes_day"))}</div>`;
    return;
  }

  const dayProgs = getProgrammesForDay(mobileEpgState.activeProgrammes, dayStr);
  if (dayProgs.length === 0) {
    stage.innerHTML = `<div class="mobile-stage-status">${escapeHtml(t("mobile_no_programmes_day"))}</div>`;
    return;
  }

  const { timeline } = buildDayTimelineElement(channel, dayStr, dayProgs, {
    showNowLine: true,
  });
  stage.appendChild(timeline);
}

export function renderMobileNowLine() {
  const line = document.getElementById("mobileNowLine");
  if (!line) return;
  const now = new Date();
  const nowMin = now.getHours() * 60 + now.getMinutes();
  line.style.top = `${nowMin * getMobileMinuteHeight()}px`;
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
    const nowMin = now.getHours() * 60 + now.getMinutes();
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
    const startDate = parseEPGDate(airing.start, airing.timeOffset || 0);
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
    document.getElementById("mobileSearchClearBtn")?.classList.add("u-hidden");
    document.getElementById("mobileSearchRow")?.classList.add("u-hidden");
    document.getElementById("mobileSearchToggleBtn")?.classList.remove("active");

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
      requestAnimationFrame(() => {
        stage.scrollTop = Math.max(
          0,
          startMin * getMobileMinuteHeight() - Math.round(stage.clientHeight * 0.25),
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
    await invoke("set_channel_logo", {
      sourceId: targetSrc,
      channelId: targetChId,
      logoUrl: result.logo,
    });
    ch.customName = result.name || null;
    ch.name = result.name || ch.originalName || ch.name;
    ch.customIcon = result.logo || null;
    ch.cachedIcon = null;
    ch.iconFailed = false;
    if (result.logo) {
      invoke("cache_logo", { url: result.logo })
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
  updateMobileChannelBar();
}

export function bindMobileEpgGestures() {
  if (mobileEpgState.swipeBound) return;
  mobileEpgState.swipeBound = true;

  const attachSwipe = (el) => {
    if (!el) return;
    let startX = 0;
    let startY = 0;
    let startTime = 0;
    el.addEventListener(
      "touchstart",
      (e) => {
        if (!e.touches || e.touches.length !== 1) return;
        startX = e.touches[0].clientX;
        startY = e.touches[0].clientY;
        startTime = Date.now();
      },
      { passive: true },
    );
    el.addEventListener(
      "touchend",
      (e) => {
        if (!e.changedTouches || e.changedTouches.length !== 1) return;
        if (mobileEpgState.searchQuery) return;
        const dx = e.changedTouches[0].clientX - startX;
        const dy = e.changedTouches[0].clientY - startY;
        const dt = Date.now() - startTime;
        if (dt < 500 && Math.abs(dx) > 64 && Math.abs(dx) > Math.abs(dy) * 1.8) {
          switchMobileChannel(dx < 0 ? 1 : -1);
        }
      },
      { passive: true },
    );
  };

  attachSwipe(document.getElementById("mobileChannelBar"));
  attachSwipe(document.getElementById("mobileEpgStage"));

  if (!mobileEpgState.nowTimer) {
    mobileEpgState.nowTimer = setInterval(() => {
      renderMobileNowLine();
    }, 60000);
  }
}
