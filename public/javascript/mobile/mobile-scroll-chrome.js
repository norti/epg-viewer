import { isAndroid } from "../application/platform.js";

const DEFAULT_OPTS = {
  hideThreshold: 28,
  showThreshold: 14,
  transitionLockMs: 200,
  userInputWindowMs: 1400,
  minOverflowPx: 60,
};

function clamp(val, min, max) {
  return Math.max(min, Math.min(max, val));
}

export function createScrollChromeController({
  hideThreshold = DEFAULT_OPTS.hideThreshold,
  showThreshold = DEFAULT_OPTS.showThreshold,
  transitionLockMs = DEFAULT_OPTS.transitionLockMs,
  userInputWindowMs = DEFAULT_OPTS.userInputWindowMs,
  minOverflowPx = DEFAULT_OPTS.minOverflowPx,
  onVisibilityChange = null,
} = {}) {
  let hidden = false;
  let accumY = 0;
  let accumX = 0;
  let lockUntil = 0;
  let lastFlipAt = -Infinity;
  let lastUserInputAt = -Infinity;
  let lastPositions = new WeakMap();

  const setHidden = (nextHidden, now = 0) => {
    const normalized = !!nextHidden;
    if (hidden === normalized) return false;
    hidden = normalized;
    accumY = 0;
    accumX = 0;
    lastFlipAt = now;
    lockUntil = now + transitionLockMs;
    if (typeof onVisibilityChange === "function") {
      onVisibilityChange(hidden);
    }
    return true;
  };

  const markUserInput = (now = Date.now()) => {
    lastUserInputAt = now;
  };

  const markTouchStart = (now = Date.now()) => {
    lastUserInputAt = now;
    accumY = 0;
    accumX = 0;
    if (now >= lastFlipAt + 80) {
      lockUntil = 0;
    }
  };

  const readClamped = (scrollTop, scrollLeft, scrollHeight, clientHeight, scrollWidth, clientWidth) => {
    const maxTop = Math.max(0, (Number(scrollHeight) || 0) - (Number(clientHeight) || 0));
    const maxLeft = Math.max(0, (Number(scrollWidth) || 0) - (Number(clientWidth) || 0));
    return {
      maxTop,
      maxLeft,
      top: clamp(Number(scrollTop) || 0, 0, maxTop),
      left: clamp(Number(scrollLeft) || 0, 0, maxLeft),
    };
  };

  const handleScroll = ({
    target,
    scrollTop = 0,
    scrollLeft = 0,
    scrollHeight = 0,
    clientHeight = 0,
    scrollWidth = 0,
    clientWidth = 0,
    allowHorizontal = false,
    forceVisible = false,
    now = Date.now(),
  } = {}) => {
    const key = target && typeof target === "object" ? target : null;
    const { maxTop, maxLeft, top, left } = readClamped(
      scrollTop,
      scrollLeft,
      scrollHeight,
      clientHeight,
      scrollWidth,
      clientWidth,
    );

    const prev = key ? lastPositions.get(key) : null;
    if (key) {
      lastPositions.set(key, { top, left });
    }

    if (forceVisible) {
      accumY = 0;
      accumX = 0;
      return setHidden(false, now);
    }

    if (now < lockUntil) {
      return false;
    }

    if (now - lastUserInputAt > userInputWindowMs) {
      accumY = 0;
      accumX = 0;
      return false;
    }

    if (!prev) {
      return false;
    }

    const dy = top - prev.top;
    const dx = left - prev.left;

    if (dy !== 0) {
      if ((accumY > 0 && dy < 0) || (accumY < 0 && dy > 0)) {
        accumY = 0;
      }
      accumY += dy;
    }

    if (allowHorizontal && dx !== 0) {
      if ((accumX > 0 && dx < 0) || (accumX < 0 && dx > 0)) {
        accumX = 0;
      }
      accumX += dx;
    } else if (!allowHorizontal) {
      accumX = 0;
    }

    if (hidden) {
      const revealV = top <= 6 || accumY <= -showThreshold;
      const revealH = allowHorizontal && (left <= 6 || accumX <= -showThreshold);
      if (revealV || revealH) {
        return setHidden(false, now);
      }
      return false;
    }

    const hideV = maxTop >= minOverflowPx && accumY >= hideThreshold;
    const hideH = allowHorizontal && maxLeft >= minOverflowPx && accumX >= hideThreshold;
    if (hideV || hideH) {
      return setHidden(true, now);
    }
    return false;
  };

  const reveal = (now = Date.now()) => {
    accumY = 0;
    accumX = 0;
    return setHidden(false, now);
  };

  const reset = ({ show = true, now = Date.now() } = {}) => {
    accumY = 0;
    accumX = 0;
    lastPositions = new WeakMap();
    if (show) {
      return setHidden(false, now);
    }
    return false;
  };

  const isHidden = () => hidden;

  return {
    markUserInput,
    markTouchStart,
    handleScroll,
    reveal,
    reset,
    isHidden,
  };
}

let chromeController = null;
let chromeBound = false;

function isChromeForceVisible() {
  if (typeof document === "undefined") return false;
  if (document.body.classList.contains("android-search-mode")) return true;
  const active = document.activeElement;
  if (!active || active === document.body) return false;
  const tag = active.tagName;
  if (tag !== "INPUT" && tag !== "SELECT" && tag !== "TEXTAREA") return false;
  const topBar = document.getElementById("mobileTopBar");
  const bottomBar = document.getElementById("mobileEpgBottomBar");
  return !!(
    (topBar && topBar.contains(active)) ||
    (bottomBar && bottomBar.contains(active))
  );
}

function getController() {
  if (!chromeController) {
    chromeController = createScrollChromeController({
      onVisibilityChange: (hidden) => {
        if (typeof document !== "undefined" && document.body) {
          document.body.classList.toggle("android-chrome-hidden", hidden);
        }
      },
    });
  }
  return chromeController;
}

export function resetMobileChromeVisibility() {
  if (!isAndroid() || typeof document === "undefined") return;
  const ctrl = getController();
  ctrl.reset({ show: true, now: Date.now() });
  document.body?.classList.remove("android-chrome-hidden");
}

function isHorizontalEpgTarget(el) {
  if (!el || el.id !== "epgViewport") return false;
  const grid = document.getElementById("epgGrid");
  return !!(grid && grid.classList.contains("layout-horizontal"));
}

export function initMobileScrollChrome() {
  if (!isAndroid() || typeof document === "undefined" || chromeBound) return;
  chromeBound = true;

  const ctrl = getController();
  const stageEl = document.getElementById("mobileEpgStage");
  const epgViewportEl = document.getElementById("epgViewport");
  const traktViewportEl = document.getElementById("traktViewport");

  const attachInputTracking = (rootEl) => {
    if (!rootEl) return;
    let touchStartX = null;
    let touchStartY = null;

    const mark = () => ctrl.markUserInput(Date.now());
    rootEl.addEventListener("pointerdown", mark, { passive: true });
    rootEl.addEventListener("wheel", mark, { passive: true });
    rootEl.addEventListener(
      "touchstart",
      (e) => {
        ctrl.markTouchStart(Date.now());
        if (e.touches && e.touches.length === 1) {
          touchStartX = e.touches[0].clientX;
          touchStartY = e.touches[0].clientY;
        } else {
          touchStartX = null;
          touchStartY = null;
        }
      },
      { passive: true },
    );
    rootEl.addEventListener(
      "touchmove",
      (e) => {
        mark();
        if (
          touchStartY !== null &&
          touchStartX !== null &&
          ctrl.isHidden() &&
          e.touches &&
          e.touches.length === 1
        ) {
          const touchDx = e.touches[0].clientX - touchStartX;
          const touchDy = e.touches[0].clientY - touchStartY;
          if (touchDy > 28 && touchDy > Math.abs(touchDx) * 1.2) {
            ctrl.reveal(Date.now());
          } else if (
            isHorizontalEpgTarget(rootEl) &&
            touchDx > 28 &&
            touchDx > Math.abs(touchDy) * 1.2 &&
            (rootEl.scrollLeft || 0) <= 2
          ) {
            ctrl.reveal(Date.now());
          }
        }
      },
      { passive: true },
    );
    rootEl.addEventListener(
      "touchend",
      () => {
        mark();
        touchStartX = null;
        touchStartY = null;
      },
      { passive: true },
    );
  };

  const onScroll = (e) => {
    const target = e.target;
    if (!target || typeof target.scrollTop !== "number") return;
    ctrl.handleScroll({
      target,
      scrollTop: target.scrollTop,
      scrollLeft: target.scrollLeft,
      scrollHeight: target.scrollHeight,
      clientHeight: target.clientHeight,
      scrollWidth: target.scrollWidth,
      clientWidth: target.clientWidth,
      allowHorizontal: isHorizontalEpgTarget(target),
      forceVisible: isChromeForceVisible(),
      now: Date.now(),
    });
  };

  [stageEl, epgViewportEl, traktViewportEl].forEach((el) => {
    if (!el) return;
    attachInputTracking(el);
  });

  if (stageEl) stageEl.addEventListener("scroll", onScroll, { passive: true });
  if (epgViewportEl) epgViewportEl.addEventListener("scroll", onScroll, { passive: true });
  if (traktViewportEl) traktViewportEl.addEventListener("scroll", onScroll, { passive: true, capture: true });

  const revealOnFocus = (e) => {
    const target = e.target;
    if (!target) return;
    const tag = target.tagName;
    if (tag === "INPUT" || tag === "SELECT" || tag === "TEXTAREA") {
      ctrl.reveal(Date.now());
    }
  };
  document.getElementById("mobileTopBar")?.addEventListener("focusin", revealOnFocus);
  document.getElementById("mobileEpgBottomBar")?.addEventListener("focusin", revealOnFocus);
}
