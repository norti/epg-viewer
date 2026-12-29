import { state, invoke, setFavoritesList } from "./application/state.js";
import { initFrontendLogger } from "./application/logger.js";
import { initPlatform, isAndroid, moveTaskToBack } from "./application/platform.js";
import {
  t,
  setLanguage,
  resolveDefaultLanguage,
  addLanguageChangeListener,
} from "./application/i18n.js";
import { Icons } from "./utils/icons.js";
import { registerTraktIcons } from "./trakt/trakt-icons.js";
import {
  updateAllFavBtnState,
  updateLayoutButtonUi,
  updateGridCornerButton,
  renderEmptySourcesState,
} from "./application/ui.js";
import {
  initSources,
  applySourcesUi,
} from "./application/sources.js";
import {
  initFavorites,
  renderFavoritesList,
} from "./application/favorites.js";
import { initChannels } from "./application/channels.js";
import {
  initEpg,
  fetchEPG,
  navigateDate,
  setupDateSelector,
  renderEPG,
  scrollToNow,
} from "./application/epg.js";
import { initTmdb, closeFixOverlay } from "./tmdb/tmdb.js";
import { initModal } from "./application/modal.js";
import { initSettings } from "./application/settings.js";
import { scheduleStartupUpdateCheck } from "./application/updater.js";
import { initTraktUI, isTraktMode, exitTraktMode } from "./trakt/trakt-ui.js";
import { initGoogleUI } from "./google/google-ui.js";
import {
  initMobileShell,
  refreshMobileShellLabels,
  syncMobileNavState,
  syncMobileSourceDropdown,
  hasMobileSearchActive,
  clearAndCloseMobileSearch,
} from "./mobile/mobile-shell.js";
import { closeMobileChannelSheet } from "./mobile/mobile-channel-sheet.js";
import { initMobileBackStack } from "./mobile/mobile-back-stack.js";

function initHeaderScroll() {
  const scrollArea = document.getElementById("headerScrollArea");
  const leftBtn = document.getElementById("headerScrollLeftBtn");
  const rightBtn = document.getElementById("headerScrollRightBtn");
  if (!scrollArea || !leftBtn || !rightBtn) return;

  const updateScrollButtons = () => {
    const maxScroll = scrollArea.scrollWidth - scrollArea.clientWidth;
    const hasOverflow = maxScroll > 2;
    leftBtn.classList.toggle("u-hidden", !hasOverflow || scrollArea.scrollLeft <= 1);
    rightBtn.classList.toggle("u-hidden", !hasOverflow || scrollArea.scrollLeft >= maxScroll - 1);
  };

  leftBtn.onclick = () => {
    scrollArea.scrollBy({ left: -220, behavior: "smooth" });
  };
  rightBtn.onclick = () => {
    scrollArea.scrollBy({ left: 220, behavior: "smooth" });
  };

  scrollArea.addEventListener(
    "wheel",
    (e) => {
      if (scrollArea.scrollWidth <= scrollArea.clientWidth) return;
      if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
        e.preventDefault();
        scrollArea.scrollLeft += e.deltaY;
      }
    },
    { passive: false },
  );

  scrollArea.addEventListener("scroll", updateScrollButtons, { passive: true });
  window.addEventListener("resize", updateScrollButtons);

  if (typeof ResizeObserver === "function") {
    const ro = new ResizeObserver(updateScrollButtons);
    ro.observe(scrollArea);
  }
  if (typeof MutationObserver === "function") {
    const mo = new MutationObserver(() => requestAnimationFrame(updateScrollButtons));
    mo.observe(scrollArea, {
      subtree: true,
      attributes: true,
      attributeFilter: ["class"],
      childList: true,
    });
  }

  requestAnimationFrame(updateScrollButtons);
}

async function init() {
  initFrontendLogger();
  await initPlatform();

  registerTraktIcons();
  Icons.replace();

  const initDataPromise = Promise.allSettled([
    invoke("get_settings"),
    invoke("get_sources"),
    invoke("get_favorites"),
  ]);
  const countriesPromise = import("./utils/countries.js")
    .then(({ Countries }) => {
      Countries.populateSelect("sourceCountrySelect", {
        format: "source",
        selected: "HU",
      });
    })
    .catch((err) => console.error("Countries betöltési hiba:", err));

  if (!isAndroid()) {
    initHeaderScroll();
  }
  initSources();
  initChannels();
  initEpg();
  initModal();

  const [settingsRes, sourcesRes, favsRes] = await initDataPromise;

  if (settingsRes.status === "fulfilled" && settingsRes.value) {
    state.settings = settingsRes.value;
  } else {
    if (settingsRes.status === "rejected") {
      console.error("Nem sikerült lekérni a beállításokat:", settingsRes.reason);
    }
    state.settings = {};
  }

  if (sourcesRes.status === "fulfilled" && Array.isArray(sourcesRes.value)) {
    state.sources = sourcesRes.value;
  } else {
    if (sourcesRes.status === "rejected") {
      console.error("Failed to load sources during init:", sourcesRes.reason);
    }
    state.sources = [];
  }

  if (favsRes.status === "fulfilled") {
    setFavoritesList(favsRes.value);
  } else {
    console.error("Failed to load favorites during init:", favsRes.reason);
    setFavoritesList([]);
  }

  const initialLang = state.settings.language || resolveDefaultLanguage();
  try {
    await setLanguage(initialLang, {
      persist: !state.settings.language,
      notify: false,
    });
  } catch (err) {
    console.error("Failed to initialize language:", err);
  }

  if (state.settings.view_step_min) {
    state.currentStepMin = parseInt(state.settings.view_step_min, 10);
  }
  if (state.settings.view_minute_height) {
    state.currentMinuteHeight = parseFloat(state.settings.view_minute_height);
  }
  if (
    state.settings.view_layout === "horizontal" ||
    state.settings.view_layout === "vertical"
  ) {
    state.currentLayout = state.settings.view_layout;
  }

  const viewSelect = document.getElementById("viewSelect");
  if (viewSelect) {
    viewSelect.value = String(state.currentStepMin);
  }

  if (state.sources.length > 0) {
    if (
      state.settings.current_source_id &&
      (state.settings.current_source_id === "__ALL_FAVORITES__" ||
        state.sources.some((s) => s.id === state.settings.current_source_id))
    ) {
      state.currentSourceId = state.settings.current_source_id;
    } else {
      state.currentSourceId = "__ALL_FAVORITES__";
    }
  } else {
    state.currentSourceId = "";
  }

  if (isAndroid()) {
    initMobileShell();
    initMobileBackStack({
      t,
      closeFixOverlay,
      closeChannelSheet: closeMobileChannelSheet,
      hasActiveSearch: hasMobileSearchActive,
      clearSearch: clearAndCloseMobileSearch,
      isTraktMode,
      exitTraktMode,
      state,
      renderEPG,
      scrollToNow,
      moveTaskToBack,
    });
  }
  initTmdb();
  initSettings();
  initFavorites();
  applySourcesUi();
  updateLayoutButtonUi();

  addLanguageChangeListener(() => {
    updateLayoutButtonUi();
    updateGridCornerButton();
    setupDateSelector();
    renderEPG();
    applySourcesUi();
    if (
      document
        .getElementById("favoritesModalOverlay")
        ?.classList.contains("active")
    ) {
      renderFavoritesList();
    }
    if (state.sources.length === 0) {
      const statusEl = document.getElementById("status");
      if (statusEl) statusEl.textContent = t("status_ready");
    }
  });

  await Promise.all([
    initTraktUI().catch((err) => console.error("Trakt UI init error:", err)),
    initGoogleUI().catch((err) => console.error("Google UI init error:", err)),
    countriesPromise,
  ]);

  if (isAndroid()) {
    refreshMobileShellLabels();
    syncMobileNavState();
  }

  const prevDayBtn = document.getElementById("prevDayBtn");
  if (prevDayBtn) prevDayBtn.onclick = () => navigateDate(-1);
  const nextDayBtn = document.getElementById("nextDayBtn");
  if (nextDayBtn) nextDayBtn.onclick = () => navigateDate(1);

  if (state.sources.length > 0) {
    const sourceSelect = document.getElementById("sourceSelect");
    if (sourceSelect) sourceSelect.value = state.currentSourceId;
    if (isAndroid()) {
      syncMobileSourceDropdown();
    }
    updateAllFavBtnState();
    await fetchEPG();
  } else {
    updateAllFavBtnState();
    const statusEl = document.getElementById("status");
    if (statusEl) statusEl.textContent = t("status_ready");
    renderEmptySourcesState();
  }

  scheduleStartupUpdateCheck();
}

const runInit = () => {
  init().catch((err) => {
    console.error("Startup init failed:", err);
    const statusEl = document.getElementById("status");
    if (statusEl) {
      const msg = err?.message || String(err || "");
      statusEl.textContent = msg ? `${t("status_error")} (${msg})` : t("status_error");
    }
  });
};

if (document.readyState === "loading") {
  window.addEventListener("DOMContentLoaded", runInit, { once: true });
} else {
  runInit();
}
