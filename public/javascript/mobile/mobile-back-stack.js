import { closeMobilePosterLightbox } from "./mobile-lightbox.js";
import { closeCalendarDropdown } from "../google/google-ui.js";
import { resetMobileChromeVisibility } from "./mobile-scroll-chrome.js";

export function createBackHandler({
  isOverlayActive,
  isVisible,
  clickButton,
  closeLightbox,
  closeFixOverlay,
  closeChannelSheet,
  closeGoogleCalendarDropdown,
  hasActiveSearch,
  clearSearch,
  isTraktMode,
  exitTraktMode,
  hasMultiDayChannel,
  exitMultiDayChannel,
  showExitToast,
  nowMs = () => Date.now(),
  exitWindowMs = 2000,
}) {
  let lastHomeBackAt = null;

  return function handleAndroidBack() {
    // 1. Top confirmation / prompt / sub-modals (use cancel/close button so Promises resolve)
    if (isOverlayActive("customConfirmOverlay")) {
      const cancelVisible = isVisible("customConfirmCancelBtn");
      clickButton(cancelVisible ? "customConfirmCancelBtn" : "customConfirmOkBtn");
      return true;
    }
    if (isOverlayActive("customPromptOverlay")) {
      clickButton("customPromptCancelBtn");
      return true;
    }
    if (isOverlayActive("restoreOptionsOverlay")) {
      clickButton("restoreOptionsCancelBtn");
      return true;
    }
    if (isOverlayActive("logoSearchModal")) {
      clickButton("logoSearchClose");
      return true;
    }
    if (isOverlayActive("missingLogosModal")) {
      clickButton("missingLogosClose");
      return true;
    }
    if (isOverlayActive("channelEditModalOverlay")) {
      clickButton("channelEditCloseBtn");
      return true;
    }
    if (isOverlayActive("updateAvailableOverlay")) {
      clickButton("updateModalClose");
      return true;
    }
    if (isOverlayActive("diagLogModalOverlay")) {
      clickButton("diagLogModalClose");
      return true;
    }

    // 2. Poster Lightbox (M4)
    if (isOverlayActive("mobileLightboxOverlay")) {
      closeLightbox?.();
      return true;
    }

    // 3. TMDB Fix Overlay inside Programme Modal
    if (isVisible("modalFixOverlay")) {
      closeFixOverlay?.();
      return true;
    }

    // 4. Channel Picker Bottom Sheet
    if (isOverlayActive("mobileChannelSheetOverlay")) {
      closeChannelSheet?.();
      return true;
    }

    // 5. Programme Detail Modal
    if (isOverlayActive("modalOverlay")) {
      clickButton("modalClose");
      return true;
    }

    // 6. Favorites Modal
    if (isOverlayActive("favoritesModalOverlay")) {
      clickButton("favoritesModalClose");
      return true;
    }

    // 7. Settings Modal (close open Google Calendar dropdown first)
    if (isOverlayActive("settingsOverlay")) {
      if (isVisible("googleCalendarDropdownMenu")) {
        closeGoogleCalendarDropdown?.();
        return true;
      }
      clickButton("settingsClose");
      return true;
    }

    // 8. Active mobile search
    if (hasActiveSearch?.()) {
      clearSearch?.();
      return true;
    }

    // 9. Trakt mode -> back to EPG
    if (isTraktMode?.()) {
      exitTraktMode?.();
      return true;
    }

    // 10. Multi-day single-channel view -> back to day view
    if (hasMultiDayChannel?.()) {
      exitMultiDayChannel?.();
      return true;
    }

    // 11. Home screen double-back to minimize/exit
    const now = nowMs();
    if (lastHomeBackAt !== null && now - lastHomeBackAt <= exitWindowMs) {
      lastHomeBackAt = null;
      return false;
    }
    lastHomeBackAt = now;
    showExitToast?.();
    return true;
  };
}

let toastTimer = null;

export function showMobileBackToast(message) {
  const toast = document.getElementById("mobileBackToast");
  if (!toast) return;
  toast.textContent = message;
  toast.classList.remove("u-hidden");
  toast.classList.add("visible");
  if (toastTimer) clearTimeout(toastTimer);
  toastTimer = setTimeout(() => {
    toast.classList.remove("visible");
    toast.classList.add("u-hidden");
  }, 2000);
}

export function initMobileBackStack({
  t,
  closeFixOverlay,
  closeChannelSheet,
  hasActiveSearch,
  clearSearch,
  isTraktMode,
  exitTraktMode,
  state,
  renderEPG,
  scrollToNow,
  moveTaskToBack,
}) {
  const isOverlayActive = (id) => {
    const el = document.getElementById(id);
    return !!(el && el.classList.contains("active") && !el.classList.contains("u-hidden"));
  };

  const isVisible = (id) => {
    const el = document.getElementById(id);
    return !!(el && !el.classList.contains("u-hidden"));
  };

  const clickButton = (id) => {
    const el = document.getElementById(id);
    if (el) el.click();
  };

  const handler = createBackHandler({
    isOverlayActive,
    isVisible,
    clickButton,
    closeLightbox: () => closeMobilePosterLightbox(),
    closeFixOverlay,
    closeChannelSheet,
    closeGoogleCalendarDropdown: () => closeCalendarDropdown(),
    hasActiveSearch,
    clearSearch,
    isTraktMode,
    exitTraktMode,
    hasMultiDayChannel: () => !!state.activeSingleChannelId,
    exitMultiDayChannel: () => {
      state.activeSingleChannelId = null;
      resetMobileChromeVisibility();
      renderEPG();
      scrollToNow?.();
    },
    showExitToast: () => showMobileBackToast(t("mobile_back_press_again_exit")),
  });

  window.__epgHandleAndroidBack = handler;
  window.addEventListener("android-back-pressed", () => {
    const handled = handler();
    if (!handled) {
      moveTaskToBack?.().catch(() => {});
    }
  });

  return handler;
}
