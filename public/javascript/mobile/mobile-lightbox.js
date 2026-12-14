import { t } from "../application/i18n.js";
import { iconHtml, escapeHtml } from "../application/ui.js";

const MIN_ZOOM_SCALE = 1;
const MAX_ZOOM_SCALE = 3.5;

let lightboxSeq = 0;
let currentScale = 1;
let currentPanX = 0;
let currentPanY = 0;

/** Clamp poster zoom scale between min and max bounds. */
export function clampZoomScale(scale, min = MIN_ZOOM_SCALE, max = MAX_ZOOM_SCALE) {
  if (typeof scale !== "number" || !Number.isFinite(scale)) return min;
  return Math.min(max, Math.max(min, scale));
}

/** Clamp pan offset symmetrically around zero. */
export function clampPanOffset(offset, maxOffset) {
  if (typeof offset !== "number" || !Number.isFinite(offset)) return 0;
  const bound =
    typeof maxOffset === "number" && Number.isFinite(maxOffset) && maxOffset > 0
      ? maxOffset
      : 0;
  if (bound === 0) return 0;
  return Math.min(bound, Math.max(-bound, offset));
}

/** Compute next zoom scale from pinch touch distances. */
export function computePinchScale(
  startDist,
  currentDist,
  baseScale,
  min = MIN_ZOOM_SCALE,
  max = MAX_ZOOM_SCALE,
) {
  if (
    typeof startDist !== "number" ||
    !Number.isFinite(startDist) ||
    startDist <= 0 ||
    typeof currentDist !== "number" ||
    !Number.isFinite(currentDist) ||
    currentDist <= 0
  ) {
    return clampZoomScale(baseScale, min, max);
  }
  const safeBase = clampZoomScale(baseScale, min, max);
  return clampZoomScale(safeBase * (currentDist / startDist), min, max);
}

function getTouchDistance(t1, t2) {
  const dx = (t2.clientX || 0) - (t1.clientX || 0);
  const dy = (t2.clientY || 0) - (t1.clientY || 0);
  return Math.hypot(dx, dy);
}

function applyImageTransform(img) {
  if (!img || !img.style) return;
  if (currentScale <= 1) {
    currentScale = 1;
    currentPanX = 0;
    currentPanY = 0;
  } else {
    const stage = typeof document !== "undefined" ? document.getElementById("mobileLightboxStage") : null;
    const maxPanX = stage ? Math.max(80, (stage.clientWidth || 320) * (currentScale - 1) * 0.55) : 320;
    const maxPanY = stage ? Math.max(80, (stage.clientHeight || 480) * (currentScale - 1) * 0.55) : 480;
    currentPanX = clampPanOffset(currentPanX, maxPanX);
    currentPanY = clampPanOffset(currentPanY, maxPanY);
  }
  img.style.transform = `translate3d(${currentPanX}px, ${currentPanY}px, 0) scale(${currentScale})`;
}

function bindStageGestures(overlay, stage, img) {
  let lastTapAt = 0;
  let mode = null; // "pinch" | "pan" | "swipe-close" | null
  let pinchStartDist = 0;
  let pinchBaseScale = 1;
  let dragStartX = 0;
  let dragStartY = 0;
  let dragBasePanX = 0;
  let dragBasePanY = 0;
  let moved = false;

  stage.addEventListener(
    "touchstart",
    (e) => {
      if (!e.touches || e.touches.length === 0) return;
      moved = false;
      if (e.touches.length === 2) {
        mode = "pinch";
        pinchStartDist = getTouchDistance(e.touches[0], e.touches[1]);
        pinchBaseScale = currentScale;
        img.classList.add("is-interacting");
      } else if (e.touches.length === 1) {
        dragStartX = e.touches[0].clientX;
        dragStartY = e.touches[0].clientY;
        dragBasePanX = currentPanX;
        dragBasePanY = currentPanY;
        mode = currentScale > 1 ? "pan" : "swipe-close";
      }
    },
    { passive: true },
  );

  stage.addEventListener(
    "touchmove",
    (e) => {
      if (!e.touches) return;
      if (mode === "pinch" && e.touches.length === 2) {
        e.preventDefault();
        moved = true;
        const dist = getTouchDistance(e.touches[0], e.touches[1]);
        currentScale = computePinchScale(pinchStartDist, dist, pinchBaseScale);
        applyImageTransform(img);
        return;
      }
      if (e.touches.length !== 1) return;
      const dx = e.touches[0].clientX - dragStartX;
      const dy = e.touches[0].clientY - dragStartY;
      if (Math.abs(dx) > 6 || Math.abs(dy) > 6) moved = true;

      if (mode === "pan" && currentScale > 1) {
        e.preventDefault();
        img.classList.add("is-interacting");
        currentPanX = dragBasePanX + dx;
        currentPanY = dragBasePanY + dy;
        applyImageTransform(img);
      }
    },
    { passive: false },
  );

  stage.addEventListener("touchend", (e) => {
    img.classList.remove("is-interacting");
    if (e.touches && e.touches.length > 0) {
      if (e.touches.length === 1) {
        mode = currentScale > 1 ? "pan" : "swipe-close";
        dragStartX = e.touches[0].clientX;
        dragStartY = e.touches[0].clientY;
        dragBasePanX = currentPanX;
        dragBasePanY = currentPanY;
      }
      return;
    }

    const touch = e.changedTouches && e.changedTouches[0];
    if (mode === "swipe-close" && touch && currentScale === 1) {
      const dx = touch.clientX - dragStartX;
      const dy = touch.clientY - dragStartY;
      if (dy > 90 && Math.abs(dy) > Math.abs(dx) * 1.4) {
        mode = null;
        closeMobilePosterLightbox();
        return;
      }
    }

    if (!moved && touch) {
      const now = Date.now();
      if (now - lastTapAt < 300) {
        lastTapAt = 0;
        currentScale = currentScale > 1.2 ? 1 : 2;
        currentPanX = 0;
        currentPanY = 0;
        applyImageTransform(img);
      } else {
        lastTapAt = now;
        if (currentScale === 1 && e.target === stage) {
          closeMobilePosterLightbox();
        }
      }
    }
    mode = null;
  });

  stage.addEventListener("click", (e) => {
    if (currentScale === 1 && e.target === stage) {
      closeMobilePosterLightbox();
    }
  });

  overlay.addEventListener("click", (e) => {
    if (currentScale === 1 && e.target === overlay) {
      closeMobilePosterLightbox();
    }
  });
}

function ensureLightboxDom() {
  if (typeof document === "undefined" || !document.body) return null;
  let overlay = document.getElementById("mobileLightboxOverlay");
  if (overlay) return overlay;

  overlay = document.createElement("div");
  overlay.id = "mobileLightboxOverlay";
  overlay.className = "mobile-lightbox-overlay";
  overlay.innerHTML = `
    <div class="mobile-lightbox-header">
      <div class="mobile-lightbox-title" id="mobileLightboxTitle"></div>
      <button type="button" class="mobile-lightbox-close" id="mobileLightboxClose" aria-label="${escapeHtml(t("mobile_lightbox_close"))}" data-i18n-aria-label="mobile_lightbox_close">
        ${iconHtml("x", 20)}
      </button>
    </div>
    <div class="mobile-lightbox-stage" id="mobileLightboxStage">
      <div class="mobile-lightbox-loader u-hidden" id="mobileLightboxLoader">
        <span class="spinner-small"></span>
      </div>
      <img class="mobile-lightbox-img" id="mobileLightboxImg" src="" alt="Poster" />
    </div>
    <div class="mobile-lightbox-hint" id="mobileLightboxHint">${t("mobile_lightbox_hint")}</div>
  `;

  document.body.appendChild(overlay);

  const closeBtn = overlay.querySelector("#mobileLightboxClose");
  if (closeBtn) {
    closeBtn.onclick = () => closeMobilePosterLightbox();
  }

  const stage = overlay.querySelector("#mobileLightboxStage");
  const img = overlay.querySelector("#mobileLightboxImg");
  if (stage && img) {
    bindStageGestures(overlay, stage, img);
  }

  return overlay;
}

/** Refresh localized labels on the mobile lightbox if mounted. */
export function refreshMobileLightboxLabels() {
  if (typeof document === "undefined") return;
  const closeBtn = document.getElementById("mobileLightboxClose");
  if (closeBtn) {
    const label = t("mobile_lightbox_close");
    closeBtn.title = label;
    closeBtn.setAttribute("aria-label", label);
  }
  const hint = document.getElementById("mobileLightboxHint");
  if (hint) {
    hint.textContent = t("mobile_lightbox_hint");
  }
}

/** Return true if the full-screen poster lightbox is open. */
export function isMobileLightboxOpen() {
  if (typeof document === "undefined") return false;
  const overlay = document.getElementById("mobileLightboxOverlay");
  return !!overlay?.classList.contains("active");
}

/** Open the full-screen tap-to-zoom poster lightbox on Android. */
export function openMobilePosterLightbox({
  previewSrc = "",
  posterPath = "",
  title = "",
  resolveLargeSrc = null,
} = {}) {
  const overlay = ensureLightboxDom();
  if (!overlay) return;

  const seq = ++lightboxSeq;
  const titleEl = document.getElementById("mobileLightboxTitle");
  const img = document.getElementById("mobileLightboxImg");
  const loader = document.getElementById("mobileLightboxLoader");

  refreshMobileLightboxLabels();
  if (titleEl) titleEl.textContent = title || "";

  currentScale = 1;
  currentPanX = 0;
  currentPanY = 0;
  if (img) {
    img.src = previewSrc || "";
    applyImageTransform(img);
  }

  overlay.classList.add("active");

  if (posterPath && typeof resolveLargeSrc === "function") {
    if (loader) loader.classList.remove("u-hidden");
    Promise.resolve(resolveLargeSrc(posterPath))
      .then((resolved) => {
        if (seq !== lightboxSeq || !isMobileLightboxOpen()) return;
        if (resolved && img && img.src !== resolved) {
          img.src = resolved;
        }
      })
      .catch(() => {})
      .finally(() => {
        if (seq === lightboxSeq && loader) {
          loader.classList.add("u-hidden");
        }
      });
  } else if (loader) {
    loader.classList.add("u-hidden");
  }
}

/** Close and reset the full-screen poster lightbox. */
export function closeMobilePosterLightbox() {
  lightboxSeq++;
  currentScale = 1;
  currentPanX = 0;
  currentPanY = 0;
  if (typeof document === "undefined") return;
  const overlay = document.getElementById("mobileLightboxOverlay");
  const img = document.getElementById("mobileLightboxImg");
  const loader = document.getElementById("mobileLightboxLoader");
  if (overlay) {
    overlay.classList.remove("active");
  }
  if (img) {
    img.src = "";
    applyImageTransform(img);
  }
  if (loader) {
    loader.classList.add("u-hidden");
  }
}
