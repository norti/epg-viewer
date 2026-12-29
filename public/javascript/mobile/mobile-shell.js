import { state, invoke } from "../application/state.js";
import { t, addLanguageChangeListener } from "../application/i18n.js";
import { isAndroid } from "../application/platform.js";
import {
  iconHtml,
  escapeHtml,
  attachLiveSearchInput,
  updateAllFavBtnState,
} from "../application/ui.js";
import { toggleAllFavoritesView } from "../application/sources.js";
import {
  fetchEPG,
  navigateDate,
  renderEPG,
  scrollToNow,
  jumpToTodayNow,
  setGridTimeStep,
  getVisibleMinuteOfDay,
  scrollToMinuteOfDay,
  hasDesktopGridDataForCurrentSource,
  ensureDayActiveChannels,
} from "../application/epg.js";
import { openFavoritesModal } from "../application/favorites.js";
import {
  bindMobileEpgGestures,
  editActiveChannel,
  getActiveMobileChannel,
  getMobileSearchQuery,
  getMobileVisibleMinuteOfDay,
  openMobileChannelPicker,
  renderMobileEPG,
  resetMobileEpgView,
  runMobileSearch,
  scrollMobileToMinuteOfDay,
  setMobileSearchQuery,
  switchMobileChannel,
  syncMobileBottomBarVisibility,
  syncMobileDateSelectFromDesktop,
  toggleActiveChannelFavorite,
} from "./mobile-epg.js";
import {
  initMobileViewport,
  applyAndroidGridSizing,
  getEffectiveAndroidGridCols,
  setAndroidGridCols,
  isAndroidMultiViewMode,
  isAndroidSingleColumnMode,
} from "./mobile-viewport.js";
import {
  closeMobileChannelSheet,
  isMobileChannelSheetOpen,
  refreshChannelSheetLabels,
} from "./mobile-channel-sheet.js";
import { refreshMobileLightboxLabels } from "./mobile-lightbox.js";
import {
  isTraktMode,
  exitTraktMode,
  switchTraktSubView,
  detachFromModal,
  triggerManualTraktSync,
} from "../trakt/trakt-ui.js";
import { detachGoogleCalendarFromModal } from "../google/google-ui.js";
import { hidePosterZoom, closeFixOverlay } from "../tmdb/tmdb.js";
import {
  initMobileScrollChrome,
  resetMobileChromeVisibility,
} from "./mobile-scroll-chrome.js";
import { openSettingsModal, closeSettingsModal } from "../application/settings.js";

let shellMounted = false;
let searchInputCtrl = null;

function buildMobileShellDom() {
  if (shellMounted && document.getElementById("mobileTopBar")) return;

  const topBar = document.createElement("section");
  topBar.id = "mobileTopBar";
  topBar.className = "mobile-top-bar";
  topBar.innerHTML = `
    <div class="mobile-top-row-collapsible epg-only">
      <div class="mobile-top-row-inner">
        <div class="mobile-top-row">
          <button type="button" class="active-channel-badge mobile-active-channel-badge u-hidden" id="mobileActiveChannelBadge">
            <img class="active-channel-logo u-hidden" id="mobileActiveChannelLogo" src="" alt="" />
            <span class="active-channel-name" id="mobileActiveChannelName"></span>
          </button>
          <select id="mobileSourceSelect" class="mobile-source-select"></select>
          <select id="mobileViewSelect" class="mobile-view-select" aria-label="${escapeHtml(t("mobile_view_step_aria"))}" data-i18n-aria-label="mobile_view_step_aria">
            <option value="60">1ó</option>
            <option value="30">30p</option>
            <option value="20" selected>20p</option>
            <option value="10">10p</option>
            <option value="5">5p</option>
          </select>
          <button type="button" class="btn mobile-now-btn mobile-single-now-btn u-hidden" id="mobileSingleNowBtn">MOST</button>
          <select id="mobileColsSelect" class="mobile-cols-select u-hidden" aria-label="${escapeHtml(t("mobile_grid_cols_aria"))}" data-i18n-aria-label="mobile_grid_cols_aria">
            <option value="1">1</option>
            <option value="2">2</option>
            <option value="3" selected>3</option>
            <option value="4">4</option>
            <option value="5">5</option>
          </select>
          <button type="button" class="btn btn-icon-only mobile-icon-btn mobile-layout-toggle-btn u-hidden" id="mobileLayoutToggleBtn" aria-label="${escapeHtml(t("mobile_layout_toggle_title"))}" data-i18n-aria-label="mobile_layout_toggle_title" title="${escapeHtml(t("mobile_layout_toggle_title"))}" data-i18n-title="mobile_layout_toggle_title">
            ${iconHtml("layout-rows", 16)}
          </button>
          <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobileAllFavBtn" aria-label="${escapeHtml(t("favorites_heading"))}" data-i18n-aria-label="favorites_heading">
            <span id="mobileAllFavIcon">${iconHtml("star", 16)}</span>
          </button>
        </div>
      </div>
    </div>

    <div class="mobile-channel-bar epg-only u-hidden" id="mobileChannelBar">
      <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobilePrevChannelBtn" aria-label="${escapeHtml(t("mobile_prev_channel"))}" data-i18n-aria-label="mobile_prev_channel" title="${escapeHtml(t("mobile_prev_channel"))}" data-i18n-title="mobile_prev_channel">
        ${iconHtml("chevron-left", 16)}
      </button>
      <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobileChannelFavBtn" aria-label="${escapeHtml(t("toggle_channel_fav"))}" data-i18n-aria-label="toggle_channel_fav">
        ${iconHtml("star", 16)}
      </button>
      <button type="button" class="mobile-channel-picker-btn" id="mobileChannelPickerBtn">
        <span class="mobile-channel-bar-logo" id="mobileChannelLogo"></span>
        <span class="mobile-channel-bar-text">
          <span class="mobile-channel-bar-name" id="mobileChannelName"></span>
          <span class="mobile-channel-bar-hint" id="mobileChannelHint"></span>
        </span>
        <span class="mobile-channel-bar-caret">${iconHtml("chevron-down", 15)}</span>
      </button>
      <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobileChannelMultiDayBtn" aria-label="${escapeHtml(t("mobile_multiday_title"))}" data-i18n-aria-label="mobile_multiday_title">
        ${iconHtml("calendar-event", 16)}
      </button>
      <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobileChannelEditBtn" aria-label="${escapeHtml(t("channel_edit_title"))}" data-i18n-aria-label="channel_edit_title">
        ${iconHtml("pencil", 16)}
      </button>
      <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobileNextChannelBtn" aria-label="${escapeHtml(t("mobile_next_channel"))}" data-i18n-aria-label="mobile_next_channel" title="${escapeHtml(t("mobile_next_channel"))}" data-i18n-title="mobile_next_channel">
        ${iconHtml("chevron-right", 16)}
      </button>
    </div>

    <div class="mobile-trakt-subbar u-hidden" id="mobileTraktSubbar">
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="dashboard" id="mobileTraktDashBtn">Dashboard</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="watchlist" id="mobileTraktWlBtn">Watchlist</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="watchlist_epg" id="mobileTraktWlEpgBtn">EPG</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="calendar_my" id="mobileTraktMyCalBtn">Naptár</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="calendar_global" id="mobileTraktGlobCalBtn">Globális</button>
      <button type="button" class="btn btn-icon-only mobile-trakt-tab" id="mobileTraktSyncBtn">${iconHtml("trakt-sync", 14)}</button>
    </div>
    <div class="mobile-trakt-status-bar u-hidden" id="mobileTraktStatusBar"></div>
  `;

  const stage = document.createElement("main");
  stage.id = "mobileEpgStage";
  stage.className = "mobile-epg-stage";

  const epgBottomBar = document.createElement("section");
  epgBottomBar.id = "mobileEpgBottomBar";
  epgBottomBar.className = "mobile-epg-bottom-bar epg-only";
  epgBottomBar.innerHTML = `
    <div class="mobile-bottom-bar-collapsible">
      <div class="mobile-bottom-bar-inner">
        <div class="mobile-date-row" id="mobileDateRow">
          <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobilePrevDayBtn" aria-label="${escapeHtml(t("mobile_prev_day_aria"))}" data-i18n-aria-label="mobile_prev_day_aria">
            ${iconHtml("chevron-left", 16)}
          </button>
          <select id="mobileDateSelect" class="mobile-date-select"></select>
          <button type="button" class="btn btn-icon-only mobile-icon-btn" id="mobileNextDayBtn" aria-label="${escapeHtml(t("mobile_next_day_aria"))}" data-i18n-aria-label="mobile_next_day_aria">
            ${iconHtml("chevron-right", 16)}
          </button>
          <button type="button" class="btn mobile-now-btn" id="mobileNowBtn">MOST</button>
        </div>

        <div class="mobile-search-row u-hidden" id="mobileSearchRow">
          <div class="search-input-wrap">
            <input type="text" id="mobileSearchInput" autocomplete="off" />
            <button type="button" class="search-input-clear-btn mobile-search-close-btn" id="mobileSearchClearBtn" aria-label="${escapeHtml(t("mobile_close_search_aria"))}" data-i18n-aria-label="mobile_close_search_aria">
              ${iconHtml("x", 15)}
            </button>
          </div>
        </div>
      </div>
    </div>
  `;

  const bottomNav = document.createElement("nav");
  bottomNav.id = "mobileBottomNav";
  bottomNav.className = "mobile-bottom-nav";
  bottomNav.innerHTML = `
    <button type="button" class="mobile-nav-item active" id="mobileNavEpgBtn">
      <span class="mobile-nav-icon">${iconHtml("device-tv-old", 20)}</span>
      <span class="mobile-nav-label" id="mobileNavEpgLabel">EPG</span>
    </button>
    <button type="button" class="mobile-nav-item" id="mobileNavFavBtn">
      <span class="mobile-nav-icon">${iconHtml("star", 20)}</span>
      <span class="mobile-nav-label" id="mobileNavFavLabel">Kedvencek</span>
    </button>
    <button type="button" class="mobile-nav-item" id="mobileNavSearchBtn">
      <span class="mobile-nav-icon">${iconHtml("search", 20)}</span>
      <span class="mobile-nav-label" id="mobileNavSearchLabel">Keresés</span>
    </button>
    <button type="button" class="mobile-nav-item" id="mobileNavTraktBtn">
      <span class="mobile-nav-icon">
        <img src="images/trakt/logo.svg" alt="Trakt" class="mobile-trakt-nav-img" />
      </span>
      <span class="mobile-nav-label" id="mobileNavTraktLabel">Trakt</span>
    </button>
    <button type="button" class="mobile-nav-item" id="mobileNavSettingsBtn">
      <span class="mobile-nav-icon">${iconHtml("settings", 20)}</span>
      <span class="mobile-nav-label" id="mobileNavSettingsLabel">Beállítások</span>
    </button>
  `;

  const toast = document.createElement("div");
  toast.id = "mobileBackToast";
  toast.className = "mobile-back-toast u-hidden";

  const epgViewport = document.getElementById("epgViewport");
  if (epgViewport && epgViewport.parentNode) {
    epgViewport.parentNode.insertBefore(topBar, epgViewport);
    epgViewport.parentNode.insertBefore(stage, epgViewport);
    epgViewport.parentNode.insertBefore(epgBottomBar, epgViewport);
    const traktVp = document.getElementById("traktViewport");
    if (traktVp && traktVp.nextSibling) {
      traktVp.parentNode.insertBefore(bottomNav, traktVp.nextSibling);
    } else {
      document.body.appendChild(bottomNav);
    }
  } else {
    document.body.appendChild(topBar);
    document.body.appendChild(stage);
    document.body.appendChild(epgBottomBar);
    document.body.appendChild(bottomNav);
  }
  document.body.appendChild(toast);

  shellMounted = true;
}

export function syncMobileSourceDropdown() {
  if (!isAndroid()) return;
  const desktopSel = document.getElementById("sourceSelect");
  const mobileSel = document.getElementById("mobileSourceSelect");
  if (!desktopSel || !mobileSel) return;

  mobileSel.innerHTML = "";
  Array.from(desktopSel.options).forEach((opt) => {
    const cloned = document.createElement("option");
    cloned.value = opt.value;
    cloned.textContent = opt.textContent;
    mobileSel.appendChild(cloned);
  });
  mobileSel.value = state.currentSourceId || desktopSel.value;
}

export function syncMobileNavState() {
  if (!isAndroid()) return;
  const traktActive = document.body.classList.contains("trakt-mode");
  const favOpen = document
    .getElementById("favoritesModalOverlay")
    ?.classList.contains("active");
  const settingsOpen = document
    .getElementById("settingsOverlay")
    ?.classList.contains("active");
  const searchOpen =
    !traktActive &&
    !favOpen &&
    !settingsOpen &&
    !document.getElementById("mobileSearchRow")?.classList.contains("u-hidden");

  document
    .getElementById("mobileNavEpgBtn")
    ?.classList.toggle("active", !traktActive && !favOpen && !settingsOpen && !searchOpen);
  document
    .getElementById("mobileNavFavBtn")
    ?.classList.toggle("active", !!favOpen);
  document
    .getElementById("mobileNavSearchBtn")
    ?.classList.toggle("active", !!searchOpen);
  document
    .getElementById("mobileNavTraktBtn")
    ?.classList.toggle("active", traktActive && !favOpen && !settingsOpen);
  document
    .getElementById("mobileNavSettingsBtn")
    ?.classList.toggle("active", !!settingsOpen);
  document.body.classList.toggle("android-search-mode", !!searchOpen);

  document
    .getElementById("mobileTraktSubbar")
    ?.classList.toggle("u-hidden", !traktActive);
  if (!traktActive) {
    document
      .getElementById("mobileTraktStatusBar")
      ?.classList.add("u-hidden");
  }

  // Sync Trakt enabled visibility + badge
  const desktopTraktBtn = document.getElementById("traktBtn");
  const desktopBackBtn = document.getElementById("traktBackBtn");
  const traktEnabled =
    (desktopTraktBtn && !desktopTraktBtn.classList.contains("u-hidden")) ||
    (desktopBackBtn && !desktopBackBtn.classList.contains("u-hidden")) ||
    traktActive;
  document
    .getElementById("mobileNavTraktBtn")
    ?.classList.toggle("u-hidden", !traktEnabled);
}

export function refreshMobileShellLabels() {
  if (!isAndroid()) return;
  const setText = (id, key) => {
    const el = document.getElementById(id);
    if (el) el.textContent = t(key);
  };
  setText("mobileNavEpgLabel", "mobile_nav_epg");
  setText("mobileNavFavLabel", "mobile_nav_favorites");
  setText("mobileNavSearchLabel", "mobile_nav_search");
  setText("mobileNavTraktLabel", "mobile_nav_trakt");
  setText("mobileNavSettingsLabel", "mobile_nav_settings");
  setText("mobileNowBtn", "now_btn");
  setText("mobileSingleNowBtn", "now_btn");
  setText("mobileTraktDashBtn", "mobile_trakt_dashboard");
  setText("mobileTraktWlBtn", "mobile_trakt_watchlist");
  setText("mobileTraktWlEpgBtn", "mobile_trakt_watchlist_epg");
  setText("mobileTraktMyCalBtn", "mobile_trakt_calendar_my");
  setText("mobileTraktGlobCalBtn", "mobile_trakt_calendar_global");

  const mobileSyncBtn = document.getElementById("mobileTraktSyncBtn");
  if (mobileSyncBtn) {
    mobileSyncBtn.setAttribute("aria-label", t("trakt_btn_sync"));
    mobileSyncBtn.title = t("trakt_btn_sync_hint");
  }

  const searchInput = document.getElementById("mobileSearchInput");
  if (searchInput) searchInput.placeholder = t("search_placeholder");

  const viewMap = {
    60: "view_1h",
    30: "view_30m",
    20: "view_20m",
    10: "view_10m",
    5: "view_5m",
  };
  const mobileViewSel = document.getElementById("mobileViewSelect");
  if (mobileViewSel) {
    Array.from(mobileViewSel.options).forEach((opt) => {
      const k = viewMap[opt.value];
      if (k) opt.textContent = t(k);
    });
    mobileViewSel.value = String(state.currentStepMin);
  }

  refreshChannelSheetLabels();
  refreshMobileLightboxLabels();
  syncMobileSourceDropdown();
  syncMobileDateSelectFromDesktop();
}

export function hasMobileSearchActive() {
  const row = document.getElementById("mobileSearchRow");
  return !!(
    getMobileSearchQuery() ||
    (row && !row.classList.contains("u-hidden"))
  );
}

export function clearAndCloseMobileSearch() {
  searchInputCtrl?.clear();
  setMobileSearchQuery("");
  document.getElementById("mobileSearchRow")?.classList.add("u-hidden");
  document.body.classList.remove("android-search-mode");
  resetMobileChromeVisibility();
  syncMobileBottomBarVisibility();
  syncMobileNavState();
  renderMobileEPG();
}

function closeTransientMobileOverlays({ keepFavorites = false, keepSettings = false } = {}) {
  const modalOverlay = document.getElementById("modalOverlay");
  if (modalOverlay?.classList.contains("active")) {
    hidePosterZoom();
    closeFixOverlay();
    detachFromModal();
    detachGoogleCalendarFromModal();
    modalOverlay.classList.remove("active");
  }
  if (isMobileChannelSheetOpen()) {
    closeMobileChannelSheet();
  }
  if (!keepFavorites) {
    document.getElementById("favoritesModalOverlay")?.classList.remove("active");
  }
  if (!keepSettings) {
    const settingsOverlay = document.getElementById("settingsOverlay");
    if (settingsOverlay?.classList.contains("active")) {
      closeSettingsModal();
    }
  }
}

export function syncMobileMultiViewControls() {
  if (!isAndroid()) return;
  const multi = isAndroidMultiViewMode();
  const isHoriz = state.currentLayout === "horizontal";
  const layoutBtn = document.getElementById("mobileLayoutToggleBtn");
  if (layoutBtn) {
    layoutBtn.classList.toggle("u-hidden", !multi);
    layoutBtn.innerHTML = iconHtml(isHoriz ? "layout-columns" : "layout-rows", 16);
    layoutBtn.classList.toggle("active", isHoriz);
  }
  const colsSel = document.getElementById("mobileColsSelect");
  if (colsSel) {
    colsSel.classList.toggle("u-hidden", !multi || isHoriz);
    colsSel.value = String(getEffectiveAndroidGridCols());
  }
}

export function initMobileShell() {
  if (!isAndroid()) return;
  buildMobileShellDom();
  bindMobileEpgGestures();
  initMobileScrollChrome();

  // Layout toggle (hidden in phone portrait via CSS)
  const mobileLayoutToggleBtn = document.getElementById("mobileLayoutToggleBtn");
  if (mobileLayoutToggleBtn) {
    mobileLayoutToggleBtn.onclick = async () => {
      resetMobileChromeVisibility();
      const prevMin = getVisibleMinuteOfDay();
      state.currentLayout =
        state.currentLayout === "horizontal" ? "vertical" : "horizontal";
      await invoke("set_setting", {
        key: "view_layout",
        value: state.currentLayout,
      }).catch(() => {});
      syncMobileMultiViewControls();
      applyAndroidGridSizing();
      renderEPG();
      if (prevMin !== null) {
        scrollToMinuteOfDay(prevMin);
      } else {
        scrollToNow();
      }
    };
  }

  // Column count selector (1–5 columns in multi-view vertical mode)
  const mobileColsSelect = document.getElementById("mobileColsSelect");
  if (mobileColsSelect) {
    mobileColsSelect.value = String(getEffectiveAndroidGridCols());
    mobileColsSelect.onchange = async (e) => {
      const prevMin = getVisibleMinuteOfDay();
      await setAndroidGridCols(e.target.value);
      renderEPG();
      if (prevMin !== null) {
        scrollToMinuteOfDay(prevMin);
      }
    };
  }

  initMobileViewport({
    onModeChange: async (prevMode, nextMode) => {
      resetMobileChromeVisibility();
      const wasSingle = prevMode === "phone-portrait";
      const isSingle = nextMode === "phone-portrait";
      const savedMin = wasSingle ? getMobileVisibleMinuteOfDay() : getVisibleMinuteOfDay();

      applyAndroidGridSizing();
      syncMobileMultiViewControls();

      if (state.currentSourceId && state.sources.length > 0) {
        if (!isSingle && !hasDesktopGridDataForCurrentSource()) {
          await fetchEPG();
        } else if (wasSingle !== isSingle) {
          await fetchEPG();
        } else {
          renderEPG();
        }
        if (savedMin !== null && savedMin >= 1) {
          if (isSingle) scrollMobileToMinuteOfDay(savedMin);
          else scrollToMinuteOfDay(savedMin);
        } else {
          scrollToNow();
        }
      }
    },
    onResize: () => {
      syncMobileMultiViewControls();
      if (isAndroidMultiViewMode() && state.currentSourceId && state.sources.length > 0) {
        const savedMin = getVisibleMinuteOfDay();
        renderEPG();
        if (savedMin !== null) {
          scrollToMinuteOfDay(savedMin);
        }
      }
    },
  });
  syncMobileMultiViewControls();

  // Source select
  const mobileSourceSel = document.getElementById("mobileSourceSelect");
  if (mobileSourceSel) {
    mobileSourceSel.onchange = async (e) => {
      resetMobileChromeVisibility();
      state.currentSourceId = e.target.value;
      const desktopSel = document.getElementById("sourceSelect");
      if (desktopSel) desktopSel.value = state.currentSourceId;
      updateAllFavBtnState();
      await invoke("set_setting", {
        key: "current_source_id",
        value: state.currentSourceId,
      }).catch(() => {});
      await fetchEPG();
    };
  }

  // All-favorites shortcut
  const allFavBtn = document.getElementById("mobileAllFavBtn");
  if (allFavBtn) {
    allFavBtn.onclick = () => toggleAllFavoritesView();
  }

  // Time step selector
  const mobileViewSel = document.getElementById("mobileViewSelect");
  if (mobileViewSel) {
    mobileViewSel.value = String(state.currentStepMin);
    mobileViewSel.onchange = (e) => setGridTimeStep(e.target.value);
  }

  // Search toggle + live search (clear/close button stays permanently visible)
  const mobileSearchInput = document.getElementById("mobileSearchInput");
  const mobileSearchClearBtn = document.getElementById("mobileSearchClearBtn");
  searchInputCtrl = attachLiveSearchInput({
    input: mobileSearchInput,
    clearBtn: null,
    debounceMs: 280,
    onFilter: (val) => runMobileSearch(val),
  });
  if (mobileSearchInput) {
    const prevKeydown = mobileSearchInput.onkeydown;
    mobileSearchInput.onkeydown = (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        clearAndCloseMobileSearch();
        return;
      }
      prevKeydown?.(e);
    };
  }
  if (mobileSearchClearBtn) {
    mobileSearchClearBtn.onclick = (e) => {
      e.stopPropagation();
      clearAndCloseMobileSearch();
    };
  }

  // NOW buttons (date row + single-channel top row)
  const handleNowClick = () => {
    if (hasMobileSearchActive()) {
      clearAndCloseMobileSearch();
    }
    jumpToTodayNow();
  };
  const nowBtn = document.getElementById("mobileNowBtn");
  if (nowBtn) {
    nowBtn.onclick = handleNowClick;
  }
  const singleNowBtn = document.getElementById("mobileSingleNowBtn");
  if (singleNowBtn) {
    singleNowBtn.onclick = handleNowClick;
  }

  // Date navigation
  document.getElementById("mobilePrevDayBtn").onclick = () => {
    resetMobileChromeVisibility();
    navigateDate(-1);
  };
  document.getElementById("mobileNextDayBtn").onclick = () => {
    resetMobileChromeVisibility();
    navigateDate(1);
  };
  document.getElementById("mobileDateSelect").onchange = async (e) => {
    resetMobileChromeVisibility();
    state.selectedDateStr = e.target.value;
    const desktopDate = document.getElementById("dateSelect");
    if (desktopDate) desktopDate.value = state.selectedDateStr;
    syncMobileDateSelectFromDesktop();
    if (!isAndroidSingleColumnMode() && state.currentSourceId) {
      await ensureDayActiveChannels(state.currentSourceId, state.selectedDateStr);
    }
    renderEPG();
  };

  // Channel bar buttons
  document.getElementById("mobilePrevChannelBtn").onclick = () =>
    switchMobileChannel(-1);
  document.getElementById("mobileNextChannelBtn").onclick = () =>
    switchMobileChannel(1);
  document.getElementById("mobileChannelPickerBtn").onclick = () =>
    openMobileChannelPicker();
  document.getElementById("mobileChannelFavBtn").onclick = () =>
    toggleActiveChannelFavorite();
  document.getElementById("mobileChannelEditBtn").onclick = () =>
    editActiveChannel();
  document.getElementById("mobileChannelMultiDayBtn").onclick = () => {
    const ch = getActiveMobileChannel();
    if (!ch) return;
    resetMobileChromeVisibility();
    state.activeSingleChannelId =
      state.activeSingleChannelId === ch.id ? null : ch.id;
    renderEPG();
    if (!state.activeSingleChannelId) {
      scrollToNow();
    }
  };

  // Bottom navigation tabs
  document.getElementById("mobileNavEpgBtn").onclick = () => {
    resetMobileChromeVisibility();
    const wasOnEpg =
      !isTraktMode() &&
      !document.getElementById("favoritesModalOverlay")?.classList.contains("active") &&
      !document.getElementById("settingsOverlay")?.classList.contains("active") &&
      !document.getElementById("modalOverlay")?.classList.contains("active") &&
      !isMobileChannelSheetOpen();

    closeTransientMobileOverlays();
    if (isTraktMode()) {
      exitTraktMode();
    }
    if (wasOnEpg) {
      if (hasMobileSearchActive()) {
        clearAndCloseMobileSearch();
      }
      resetMobileEpgView();
    }
    syncMobileNavState();
  };
  document.getElementById("mobileNavFavBtn").onclick = () => {
    closeTransientMobileOverlays({ keepFavorites: true });
    openFavoritesModal();
    syncMobileNavState();
  };
  document.getElementById("mobileNavSearchBtn").onclick = () => {
    resetMobileChromeVisibility();
    const wasOnEpg =
      !isTraktMode() &&
      !document.getElementById("favoritesModalOverlay")?.classList.contains("active") &&
      !document.getElementById("settingsOverlay")?.classList.contains("active") &&
      !document.getElementById("modalOverlay")?.classList.contains("active") &&
      !isMobileChannelSheetOpen();

    closeTransientMobileOverlays();
    if (isTraktMode()) {
      exitTraktMode();
    }

    const row = document.getElementById("mobileSearchRow");
    if (!row) return;
    const isCurrentlyOpen = !row.classList.contains("u-hidden");
    if (wasOnEpg && isCurrentlyOpen) {
      clearAndCloseMobileSearch();
    } else {
      row.classList.remove("u-hidden");
      syncMobileBottomBarVisibility();
      syncMobileNavState();
      setTimeout(() => document.getElementById("mobileSearchInput")?.focus(), 40);
    }
  };
  document.getElementById("mobileNavTraktBtn").onclick = () => {
    resetMobileChromeVisibility();
    closeTransientMobileOverlays();
    if (!isTraktMode()) {
      switchTraktSubView("dashboard");
    }
    syncMobileNavState();
  };
  document.getElementById("mobileNavSettingsBtn").onclick = () => {
    closeTransientMobileOverlays({ keepSettings: true });
    openSettingsModal("sources");
    syncMobileNavState();
  };

  // Trakt sub-bar buttons switch sub-views directly
  document.getElementById("mobileTraktDashBtn").onclick = () => {
    resetMobileChromeVisibility();
    switchTraktSubView("dashboard");
  };
  document.getElementById("mobileTraktWlBtn").onclick = () => {
    resetMobileChromeVisibility();
    switchTraktSubView("watchlist");
  };
  document.getElementById("mobileTraktWlEpgBtn").onclick = () => {
    resetMobileChromeVisibility();
    switchTraktSubView("watchlist_epg");
  };
  document.getElementById("mobileTraktMyCalBtn").onclick = () => {
    resetMobileChromeVisibility();
    switchTraktSubView("calendar_my");
  };
  document.getElementById("mobileTraktGlobCalBtn").onclick = () => {
    resetMobileChromeVisibility();
    switchTraktSubView("calendar_global");
  };
  document.getElementById("mobileTraktSyncBtn").onclick = () =>
    triggerManualTraktSync();

  // Observe body/modal class changes so bottom nav always stays in sync
  if (typeof MutationObserver === "function") {
    let navSyncScheduled = false;
    const scheduleNavSync = () => {
      if (navSyncScheduled) return;
      navSyncScheduled = true;
      requestAnimationFrame(() => {
        navSyncScheduled = false;
        syncMobileNavState();
      });
    };
    const mo = new MutationObserver(scheduleNavSync);
    mo.observe(document.body, { attributes: true, attributeFilter: ["class"] });
    ["favoritesModalOverlay", "settingsOverlay", "traktBtn"].forEach(
      (id) => {
        const el = document.getElementById(id);
        if (el) mo.observe(el, { attributes: true, attributeFilter: ["class"] });
      },
    );
  }

  addLanguageChangeListener(() => {
    refreshMobileShellLabels();
  });

  refreshMobileShellLabels();
  syncMobileNavState();
}
