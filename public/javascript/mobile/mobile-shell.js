import { state, invoke } from "../application/state.js";
import { t, addLanguageChangeListener } from "../application/i18n.js";
import { isAndroid } from "../application/platform.js";
import {
  iconHtml,
  attachLiveSearchInput,
  updateAllFavBtnState,
} from "../application/ui.js";
import {
  fetchEPG,
  navigateDate,
  renderEPG,
  scrollToNow,
} from "../application/epg.js";
import {
  bindMobileEpgGestures,
  editActiveChannel,
  getActiveMobileChannel,
  getMobileSearchQuery,
  openMobileChannelPicker,
  renderMobileEPG,
  runMobileSearch,
  setMobileSearchQuery,
  switchMobileChannel,
  syncMobileDateSelectFromDesktop,
  toggleActiveChannelFavorite,
} from "./mobile-epg.js";
import { refreshChannelSheetLabels } from "./mobile-channel-sheet.js";
import { refreshMobileLightboxLabels } from "./mobile-lightbox.js";
import { isTraktMode, exitTraktMode, switchTraktSubView } from "../trakt/trakt-ui.js";

let shellMounted = false;
let searchInputCtrl = null;

function buildMobileShellDom() {
  if (shellMounted && document.getElementById("mobileTopBar")) return;

  const topBar = document.createElement("section");
  topBar.id = "mobileTopBar";
  topBar.className = "mobile-top-bar";
  topBar.innerHTML = `
    <div class="mobile-top-row epg-only">
      <button type="button" class="btn mobile-icon-btn" id="mobileAllFavBtn" aria-label="Favorites">
        <span id="mobileAllFavIcon">${iconHtml("star", 16)}</span>
      </button>
      <select id="mobileSourceSelect" class="mobile-source-select"></select>
      <select id="mobileViewSelect" class="mobile-view-select" aria-label="Time step">
        <option value="60">1ó</option>
        <option value="30">30p</option>
        <option value="20" selected>20p</option>
        <option value="10">10p</option>
        <option value="5">5p</option>
      </select>
      <button type="button" class="btn mobile-icon-btn" id="mobileSearchToggleBtn" aria-label="Search">
        ${iconHtml("search", 16)}
      </button>
      <button type="button" class="btn mobile-now-btn" id="mobileNowBtn">MOST</button>
    </div>

    <div class="mobile-search-row epg-only u-hidden" id="mobileSearchRow">
      <div class="search-input-wrap">
        <input type="text" id="mobileSearchInput" autocomplete="off" />
        <button type="button" class="search-input-clear-btn u-hidden" id="mobileSearchClearBtn">
          ${iconHtml("x", 14)}
        </button>
      </div>
    </div>

    <div class="mobile-date-row epg-only" id="mobileDateRow">
      <button type="button" class="btn mobile-icon-btn" id="mobilePrevDayBtn" aria-label="Previous day">
        ${iconHtml("chevron-left", 16)}
      </button>
      <select id="mobileDateSelect" class="mobile-date-select"></select>
      <button type="button" class="btn mobile-icon-btn" id="mobileNextDayBtn" aria-label="Next day">
        ${iconHtml("chevron-right", 16)}
      </button>
    </div>

    <div class="mobile-channel-bar epg-only u-hidden" id="mobileChannelBar">
      <button type="button" class="btn mobile-icon-btn" id="mobilePrevChannelBtn" aria-label="Previous channel">
        ${iconHtml("chevron-left", 16)}
      </button>
      <button type="button" class="mobile-channel-picker-btn" id="mobileChannelPickerBtn">
        <span class="mobile-channel-bar-logo" id="mobileChannelLogo"></span>
        <span class="mobile-channel-bar-text">
          <span class="mobile-channel-bar-name" id="mobileChannelName"></span>
          <span class="mobile-channel-bar-hint" id="mobileChannelHint"></span>
        </span>
        <span class="mobile-channel-bar-caret">${iconHtml("chevron-down", 15)}</span>
      </button>
      <button type="button" class="btn mobile-icon-btn" id="mobileChannelFavBtn" aria-label="Favorite channel">
        ${iconHtml("star", 16)}
      </button>
      <button type="button" class="btn mobile-icon-btn" id="mobileChannelMultiDayBtn" aria-label="Multi-day">
        ${iconHtml("calendar-event", 16)}
      </button>
      <button type="button" class="btn mobile-icon-btn" id="mobileChannelEditBtn" aria-label="Edit channel">
        ${iconHtml("pencil", 16)}
      </button>
      <button type="button" class="btn mobile-icon-btn" id="mobileNextChannelBtn" aria-label="Next channel">
        ${iconHtml("chevron-right", 16)}
      </button>
    </div>

    <div class="mobile-trakt-subbar u-hidden" id="mobileTraktSubbar">
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="dashboard" id="mobileTraktDashBtn">Dashboard</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="watchlist" id="mobileTraktWlBtn">Watchlist</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="watchlist_epg" id="mobileTraktWlEpgBtn">EPG</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="calendar_my" id="mobileTraktMyCalBtn">Naptár</button>
      <button type="button" class="btn mobile-trakt-tab" data-trakt-target="calendar_global" id="mobileTraktGlobCalBtn">Globális</button>
      <button type="button" class="btn mobile-trakt-tab" id="mobileTraktSyncBtn">${iconHtml("trakt-sync", 14)}</button>
    </div>
    <div class="mobile-trakt-status-bar u-hidden" id="mobileTraktStatusBar"></div>
  `;

  const stage = document.createElement("main");
  stage.id = "mobileEpgStage";
  stage.className = "mobile-epg-stage";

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
    <button type="button" class="mobile-nav-item" id="mobileNavTraktBtn">
      <span class="mobile-nav-icon">
        <img src="images/trakt/logo.svg" alt="Trakt" class="mobile-trakt-nav-img" />
        <span id="mobileTraktBadge" class="mobile-nav-badge u-hidden"></span>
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
    const traktVp = document.getElementById("traktViewport");
    if (traktVp && traktVp.nextSibling) {
      traktVp.parentNode.insertBefore(bottomNav, traktVp.nextSibling);
    } else {
      document.body.appendChild(bottomNav);
    }
  } else {
    document.body.appendChild(topBar);
    document.body.appendChild(stage);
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

  document
    .getElementById("mobileNavEpgBtn")
    ?.classList.toggle("active", !traktActive && !favOpen && !settingsOpen);
  document
    .getElementById("mobileNavFavBtn")
    ?.classList.toggle("active", !!favOpen);
  document
    .getElementById("mobileNavTraktBtn")
    ?.classList.toggle("active", traktActive && !favOpen && !settingsOpen);
  document
    .getElementById("mobileNavSettingsBtn")
    ?.classList.toggle("active", !!settingsOpen);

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

  const desktopBadge = document.getElementById("traktWatchlistCountBadge");
  const mobileBadge = document.getElementById("mobileTraktBadge");
  if (desktopBadge && mobileBadge) {
    const hidden = desktopBadge.classList.contains("u-hidden");
    mobileBadge.classList.toggle("u-hidden", hidden);
    mobileBadge.textContent = desktopBadge.textContent || "";
  }
}

export function refreshMobileShellLabels() {
  if (!isAndroid()) return;
  const setText = (id, key) => {
    const el = document.getElementById(id);
    if (el) el.textContent = t(key);
  };
  setText("mobileNavEpgLabel", "mobile_nav_epg");
  setText("mobileNavFavLabel", "mobile_nav_favorites");
  setText("mobileNavTraktLabel", "mobile_nav_trakt");
  setText("mobileNavSettingsLabel", "mobile_nav_settings");
  setText("mobileNowBtn", "now_btn");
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
  document.getElementById("mobileSearchToggleBtn")?.classList.remove("active");
  renderMobileEPG();
}

export function initMobileShell() {
  if (!isAndroid()) return;
  buildMobileShellDom();
  bindMobileEpgGestures();

  // Source select
  const mobileSourceSel = document.getElementById("mobileSourceSelect");
  if (mobileSourceSel) {
    mobileSourceSel.onchange = async (e) => {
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
    allFavBtn.onclick = () => {
      document.getElementById("allFavChannelsBtn")?.click();
    };
  }

  // Time step selector
  const mobileViewSel = document.getElementById("mobileViewSelect");
  if (mobileViewSel) {
    mobileViewSel.value = String(state.currentStepMin);
    mobileViewSel.onchange = (e) => {
      const desktopView = document.getElementById("viewSelect");
      if (desktopView) {
        desktopView.value = e.target.value;
        desktopView.onchange?.({ target: desktopView });
      }
    };
  }

  // Search toggle + live search
  searchInputCtrl = attachLiveSearchInput({
    input: document.getElementById("mobileSearchInput"),
    clearBtn: document.getElementById("mobileSearchClearBtn"),
    debounceMs: 280,
    onFilter: (val) => runMobileSearch(val),
  });

  const searchToggleBtn = document.getElementById("mobileSearchToggleBtn");
  if (searchToggleBtn) {
    searchToggleBtn.onclick = () => {
      const row = document.getElementById("mobileSearchRow");
      if (!row) return;
      const willOpen = row.classList.contains("u-hidden");
      if (willOpen) {
        row.classList.remove("u-hidden");
        searchToggleBtn.classList.add("active");
        setTimeout(() => document.getElementById("mobileSearchInput")?.focus(), 40);
      } else {
        clearAndCloseMobileSearch();
      }
    };
  }

  // NOW button
  const nowBtn = document.getElementById("mobileNowBtn");
  if (nowBtn) {
    nowBtn.onclick = () => {
      if (hasMobileSearchActive()) {
        clearAndCloseMobileSearch();
      }
      document.getElementById("nowBtn")?.click();
    };
  }

  // Date navigation
  document.getElementById("mobilePrevDayBtn").onclick = () => navigateDate(-1);
  document.getElementById("mobileNextDayBtn").onclick = () => navigateDate(1);
  document.getElementById("mobileDateSelect").onchange = (e) => {
    state.selectedDateStr = e.target.value;
    const desktopDate = document.getElementById("dateSelect");
    if (desktopDate) desktopDate.value = state.selectedDateStr;
    syncMobileDateSelectFromDesktop();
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
    state.activeSingleChannelId =
      state.activeSingleChannelId === ch.id ? null : ch.id;
    renderEPG();
    if (!state.activeSingleChannelId) {
      scrollToNow();
    }
  };

  // Bottom navigation tabs
  document.getElementById("mobileNavEpgBtn").onclick = () => {
    document.getElementById("favoritesModalOverlay")?.classList.remove("active");
    document.getElementById("settingsOverlay")?.classList.remove("active");
    if (isTraktMode()) {
      exitTraktMode();
    }
    syncMobileNavState();
  };
  document.getElementById("mobileNavFavBtn").onclick = () => {
    document.getElementById("settingsOverlay")?.classList.remove("active");
    document.getElementById("favListBtn")?.click();
    syncMobileNavState();
  };
  document.getElementById("mobileNavTraktBtn").onclick = () => {
    document.getElementById("favoritesModalOverlay")?.classList.remove("active");
    document.getElementById("settingsOverlay")?.classList.remove("active");
    if (!isTraktMode()) {
      switchTraktSubView("dashboard");
    }
    syncMobileNavState();
  };
  document.getElementById("mobileNavSettingsBtn").onclick = () => {
    document.getElementById("favoritesModalOverlay")?.classList.remove("active");
    document.getElementById("settingsBtn")?.click();
    syncMobileNavState();
  };

  // Trakt sub-bar buttons switch sub-views directly
  document.getElementById("mobileTraktDashBtn").onclick = () =>
    switchTraktSubView("dashboard");
  document.getElementById("mobileTraktWlBtn").onclick = () =>
    switchTraktSubView("watchlist");
  document.getElementById("mobileTraktWlEpgBtn").onclick = () =>
    switchTraktSubView("watchlist_epg");
  document.getElementById("mobileTraktMyCalBtn").onclick = () =>
    switchTraktSubView("calendar_my");
  document.getElementById("mobileTraktGlobCalBtn").onclick = () =>
    switchTraktSubView("calendar_global");
  document.getElementById("mobileTraktSyncBtn").onclick = () =>
    document.getElementById("traktSyncBtn")?.click();

  // Observe body/modal class changes so bottom nav & Trakt badge always stay in sync
  if (typeof MutationObserver === "function") {
    const mo = new MutationObserver(() => syncMobileNavState());
    mo.observe(document.body, { attributes: true, attributeFilter: ["class"] });
    ["favoritesModalOverlay", "settingsOverlay", "traktBtn", "traktWatchlistCountBadge"].forEach(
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
