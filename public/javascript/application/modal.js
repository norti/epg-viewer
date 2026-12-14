import { state, invoke, isProgrammeFavorite } from "./state.js";
import { t } from "./i18n.js";
import { isAndroid } from "./platform.js";
import { iconHtml } from "./ui.js";
import { toggleFavorite } from "./favorites.js";
import { closeUpdateModal } from "./updater.js";
import {
  hidePosterZoom,
  resetModalTmdbUi,
  renderTmdbDetailsInModal,
  getCurrentModalLang,
  closeFixOverlay,
} from "../tmdb/tmdb.js";
import { attachToModal, detachFromModal } from "../trakt/trakt-ui.js";
import {
  attachGoogleCalendarToModal,
  detachGoogleCalendarFromModal,
} from "../google/google-ui.js";

export function setModalContext(title, channel, desc, favKey = null) {
  state.currentModalTitle = title || "";
  state.currentModalDesc = desc || "";
  state.currentModalChannel = channel || null;
  state.currentModalFavKey = favKey || null;
  state.currentModalFetchIndex++;
}

export function ensureMobileModalLayout(modalContent = document.getElementById("modalContent")) {
  if (!isAndroid() || !modalContent) return;

  const topActions = modalContent.querySelector(".modal-top-actions");
  const closeBtn = document.getElementById("modalClose");
  if (topActions) {
    let channelPill = document.getElementById("mobileModalChannelPill");
    if (!channelPill) {
      channelPill = document.createElement("span");
      channelPill.id = "mobileModalChannelPill";
      channelPill.className = "mobile-modal-channel-pill u-hidden";
      if (closeBtn && closeBtn.parentNode === topActions) {
        topActions.insertBefore(channelPill, closeBtn);
      } else {
        topActions.appendChild(channelPill);
      }
    }

    const favStar = document.getElementById("modalFavStar");
    const fixBtn = document.getElementById("modalFixBtn");
    if (favStar && favStar.parentNode !== topActions) {
      topActions.insertBefore(favStar, channelPill);
    }
    if (fixBtn && fixBtn.parentNode !== topActions) {
      topActions.insertBefore(fixBtn, channelPill);
    }
  }

  const leftCol = document.getElementById("modalLeftCol");
  const posterTraktMeta = document.getElementById("modalPosterTraktMeta");
  const googleCalSection = document.getElementById("modalGoogleCalendarSection");
  if (leftCol && (posterTraktMeta || googleCalSection)) {
    let actionGroup = document.getElementById("mobileModalActionGroup");
    if (!actionGroup) {
      actionGroup = document.createElement("div");
      actionGroup.id = "mobileModalActionGroup";
      actionGroup.className = "mobile-modal-action-group u-hidden";
      leftCol.appendChild(actionGroup);
    }
    if (posterTraktMeta && posterTraktMeta.parentNode !== actionGroup) {
      actionGroup.appendChild(posterTraktMeta);
    }
    if (googleCalSection && googleCalSection.parentNode !== actionGroup) {
      actionGroup.appendChild(googleCalSection);
    }
  }
}

export async function openModal(title, time, desc, channel, options = {}) {
  state.currentModalTitle = title;
  state.currentModalDesc = desc || "";
  state.currentModalChannel = channel;
  state.currentModalFavKey = options?.favKey || options?.airing?.favKey || null;
  state.currentModalFetchIndex++;
  const fetchIndex = state.currentModalFetchIndex;

  // Set basic EPG fields immediately
  document.getElementById("modalTitle").textContent = title;
  document.getElementById("modalTime").textContent = time;
  document.getElementById("modalDesc").textContent = desc || t("modal_no_desc");
  updateModalFavStar();

  const modalContent = document.getElementById("modalContent");
  if (isAndroid() && modalContent) {
    ensureMobileModalLayout(modalContent);
    const channelPill = document.getElementById("mobileModalChannelPill");
    if (channelPill) {
      const channelName = (channel?.name || "").trim();
      channelPill.textContent = channelName;
      channelPill.classList.toggle("u-hidden", !channelName);
    }
    modalContent.scrollTop = 0;
  }

  // Close fix overlay and reset TMDB UI
  closeFixOverlay();
  resetModalTmdbUi();
  detachGoogleCalendarFromModal();

  const tmdbLoading = document.getElementById("modalTmdbLoading");
  tmdbLoading.classList.remove("u-hidden");

  document.getElementById("modalOverlay").classList.add("active");

  const lang = getCurrentModalLang();

  const isStillCurrent = () =>
    state.currentModalTitle === title &&
    fetchIndex === state.currentModalFetchIndex &&
    document.getElementById("modalOverlay").classList.contains("active");

  const fullDescPromise = options?.descTruncated
    ? invoke("get_programme_desc", {
        id: options.progMeta?.id ?? null,
        sourceId:
          options.progMeta?.sourceId ||
          options.airing?.sourceId ||
          channel?.sourceId ||
          state.currentSourceId ||
          "",
        channelId:
          options.progMeta?.channelId ||
          options.airing?.channelId ||
          channel?.id ||
          "",
        startTs: options.progMeta?.startTs ?? null,
        title,
      }).catch(() => null)
    : Promise.resolve(null);

  let resolvedDesc = desc || "";

  try {
    const [tmdbInitial, fullDesc] = await Promise.all([
      invoke("get_tmdb_details", {
        title,
        lang,
      }),
      fullDescPromise,
    ]);

    if (!isStillCurrent()) return;

    if (typeof fullDesc === "string" && fullDesc.length > 0) {
      resolvedDesc = fullDesc;
      state.currentModalDesc = fullDesc;
      const modalDescEl = document.getElementById("modalDesc");
      if (modalDescEl) {
        modalDescEl.textContent = fullDesc;
      }
    }

    let tmdbData = tmdbInitial;

    if (!tmdbData && options && options.fallbackTmdbId) {
      try {
        tmdbData = await invoke("get_tmdb_details_by_id", {
          tmdbId: Number(options.fallbackTmdbId),
          mediaType: options.fallbackMediaType || "tv",
          lang,
        });
      } catch (_) {
        // Ignore fallback lookup failure and continue with Trakt attachment
      }
      if (!isStillCurrent()) return;
    }

    tmdbLoading.classList.add("u-hidden");
    renderTmdbDetailsInModal(tmdbData, { activeLang: lang });
    attachToModal({
      title,
      tmdbId: tmdbData?.tmdbId ?? options?.fallbackTmdbId ?? null,
      mediaType: tmdbData?.mediaType ?? options?.fallbackMediaType ?? null,
      tmdbData,
    });
    attachGoogleCalendarToModal({
      title,
      desc: resolvedDesc,
      airing: options?.airing || null,
      tmdbData: tmdbData || null,
    });
  } catch (e) {
    console.warn("TMDB betöltési hiba:", e);
    try {
      const fullDesc = await fullDescPromise;
      if (isStillCurrent() && typeof fullDesc === "string" && fullDesc.length > 0) {
        resolvedDesc = fullDesc;
        state.currentModalDesc = fullDesc;
        const modalDescEl = document.getElementById("modalDesc");
        if (modalDescEl) {
          modalDescEl.textContent = fullDesc;
        }
      }
    } catch (_) {}
    if (isStillCurrent()) {
      document.getElementById("modalTmdbLoading").classList.add("u-hidden");
      attachToModal({
        title,
        tmdbId: options?.fallbackTmdbId ?? null,
        mediaType: options?.fallbackMediaType ?? null,
        tmdbData: null,
      });
      attachGoogleCalendarToModal({
        title,
        desc: resolvedDesc,
        airing: options?.airing || null,
        tmdbData: null,
      });
    }
  }
}

export function updateModalFavStar(favKeyOverride = null) {
  const star = document.getElementById("modalFavStar");
  if (!star) return;
  const favKey = favKeyOverride || state.currentModalFavKey || null;
  const isFav = isProgrammeFavorite(state.currentModalTitle, favKey);
  if (isFav) {
    star.classList.add("active");
  } else {
    star.classList.remove("active");
  }
  star.innerHTML = iconHtml(isFav ? "star-filled" : "star", 18);
}

export function initModal() {
  if (isAndroid()) {
    ensureMobileModalLayout();
  }
  document.getElementById("modalFavStar").onclick = () => {
    if (state.currentModalTitle) {
      toggleFavorite(state.currentModalTitle, state.currentModalFavKey);
    }
  };

  document.getElementById("modalClose").onclick = () => {
    hidePosterZoom();
    closeFixOverlay();
    detachFromModal();
    detachGoogleCalendarFromModal();
    document.getElementById("modalOverlay").classList.remove("active");
  };

  document.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    const confirmOverlay = document.getElementById("customConfirmOverlay");
    const promptOverlay = document.getElementById("customPromptOverlay");
    const logoSearchModal = document.getElementById("logoSearchModal");
    const missingLogosModal = document.getElementById("missingLogosModal");
    const channelEditOverlay = document.getElementById("channelEditModalOverlay");
    if (
      confirmOverlay?.classList.contains("active") ||
      promptOverlay?.classList.contains("active") ||
      logoSearchModal?.classList.contains("active") ||
      missingLogosModal?.classList.contains("active") ||
      channelEditOverlay?.classList.contains("active")
    ) {
      return;
    }

    const fixOverlay = document.getElementById("modalFixOverlay");
    const modalOverlay = document.getElementById("modalOverlay");
    if (modalOverlay?.classList.contains("active")) {
      if (fixOverlay && !fixOverlay.classList.contains("u-hidden")) {
        closeFixOverlay();
      } else {
        hidePosterZoom();
        closeFixOverlay();
        detachFromModal();
        detachGoogleCalendarFromModal();
        modalOverlay.classList.remove("active");
      }
      return;
    }

    const favOverlay = document.getElementById("favoritesModalOverlay");
    if (favOverlay?.classList.contains("active")) {
      favOverlay.classList.remove("active");
    }
  });

  document.querySelectorAll(".modal-overlay").forEach((overlay) => {
    overlay.onclick = (e) => {
      if (e.target === overlay) {
        if (
          overlay.id === "settingsOverlay" ||
          overlay.id === "channelEditModalOverlay"
        ) {
          return;
        }
        if (overlay.id === "modalOverlay") {
          hidePosterZoom();
          closeFixOverlay();
          detachFromModal();
          detachGoogleCalendarFromModal();
          overlay.classList.remove("active");
        } else if (overlay.id === "updateAvailableOverlay") {
          closeUpdateModal();
        } else {
          closeFixOverlay();
          overlay.classList.remove("active");
        }
      }
    };
  });
}
