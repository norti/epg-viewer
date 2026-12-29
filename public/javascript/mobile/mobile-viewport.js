import { state, invoke, hasTauri } from "../application/state.js";
import { isAndroid } from "../application/platform.js";

export function classifyAndroidViewport(width, height) {
  const w = Number(width) || 0;
  const h = Number(height) || 0;
  const shortestSide = Math.min(w, h);
  const isLandscape = w > h;
  if (shortestSide < 600) {
    return isLandscape ? "phone-landscape" : "phone-portrait";
  }
  return isLandscape ? "tablet-landscape" : "tablet-portrait";
}

export function getDefaultAndroidGridCols(mode) {
  switch (mode) {
    case "phone-landscape":
      return 3;
    case "tablet-portrait":
      return 3;
    case "tablet-landscape":
      return 4;
    default:
      return 1;
  }
}

export function clampAndroidGridCols(rawCols, mode) {
  const n = parseInt(String(rawCols ?? ""), 10);
  if (!Number.isFinite(n) || n < 1 || n > 5) {
    return getDefaultAndroidGridCols(mode);
  }
  return Math.min(5, Math.max(1, n));
}

export function computeAndroidColWidthPx(viewportWidth, timeColWidth, visibleCols, safeInsets = 0) {
  const avail = Math.max(180, (Number(viewportWidth) || 800) - (Number(safeInsets) || 0) - (Number(timeColWidth) || 54));
  const cols = Math.min(5, Math.max(1, Number(visibleCols) || 3));
  const raw = Math.floor(avail / cols);
  return Math.min(420, Math.max(160, raw));
}

let currentMode = "phone-portrait";
let viewportBound = false;
let resizeTimer = null;

const MODE_CLASSES = [
  "android-phone-portrait",
  "android-phone-landscape",
  "android-tablet-portrait",
  "android-tablet-landscape",
  "android-multi-view",
];

function readSafeAreaHorizontalPx() {
  if (typeof window === "undefined" || typeof getComputedStyle !== "function") return 0;
  const probe = document.getElementById("mobileTopBar") || document.body;
  if (!probe) return 0;
  const st = getComputedStyle(probe);
  const left = parseFloat(st.paddingLeft) || 0;
  const right = parseFloat(st.paddingRight) || 0;
  return left + right;
}

export function getAndroidViewportMode() {
  if (!isAndroid()) return "desktop";
  if (typeof window === "undefined") return currentMode;
  return classifyAndroidViewport(window.innerWidth, window.innerHeight);
}

export function isAndroidSingleColumnMode() {
  if (!isAndroid()) return false;
  return getAndroidViewportMode() === "phone-portrait";
}

export function isAndroidMultiViewMode() {
  if (!isAndroid()) return false;
  return getAndroidViewportMode() !== "phone-portrait";
}

export function getEffectiveAndroidGridCols() {
  const mode = getAndroidViewportMode();
  return clampAndroidGridCols(state.settings?.android_grid_cols, mode);
}

export async function setAndroidGridCols(cols) {
  const mode = getAndroidViewportMode();
  const clamped = Math.min(5, Math.max(1, parseInt(String(cols), 10) || getDefaultAndroidGridCols(mode)));
  state.settings.android_grid_cols = String(clamped);
  applyAndroidGridSizing();
  if (hasTauri()) {
    await invoke("set_setting", {
      key: "android_grid_cols",
      value: String(clamped),
    }).catch(() => {});
  }
  return clamped;
}

export function applyAndroidGridSizing() {
  if (!isAndroid() || typeof document === "undefined") return;
  const mode = getAndroidViewportMode();
  currentMode = mode;

  const body = document.body;
  if (body) {
    MODE_CLASSES.forEach((c) => body.classList.remove(c));
    body.classList.add(`android-${mode}`);
    if (mode !== "phone-portrait") {
      body.classList.add("android-multi-view");
    }
  }

  const root = document.documentElement;
  if (!root) return;

  if (mode === "phone-portrait") {
    root.style.removeProperty("--visible-cols");
    root.style.removeProperty("--epg-col-width");
    root.style.removeProperty("--channel-col-width");
    root.style.removeProperty("--channel-row-height");
    return;
  }

  const visibleCols = clampAndroidGridCols(state.settings?.android_grid_cols, mode);
  const timeColWidth = 54;
  const safeHoriz = readSafeAreaHorizontalPx();
  const colWidth = computeAndroidColWidthPx(window.innerWidth, timeColWidth, visibleCols, safeHoriz);
  const isPhoneLand = mode === "phone-landscape";
  const isHorizontal = state.currentLayout === "horizontal";

  root.style.setProperty("--visible-cols", String(visibleCols));
  root.style.setProperty("--epg-col-width", `${colWidth}px`);
  root.style.setProperty(
    "--channel-col-width",
    isHorizontal
      ? isPhoneLand
        ? `${Math.min(300, Math.max(250, Math.round((window.innerWidth - safeHoriz) * 0.32)))}px`
        : "300px"
      : `${colWidth}px`,
  );
  root.style.setProperty("--channel-row-height", isPhoneLand ? "78px" : "80px");
}

export function initMobileViewport({ onModeChange, onResize } = {}) {
  if (!isAndroid() || typeof window === "undefined") return;
  currentMode = getAndroidViewportMode();
  applyAndroidGridSizing();

  if (viewportBound) return;
  viewportBound = true;

  const handleResize = () => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
      const prevMode = currentMode;
      const nextMode = getAndroidViewportMode();
      if (prevMode !== nextMode) {
        if (typeof onModeChange === "function") {
          onModeChange(prevMode, nextMode);
        } else {
          applyAndroidGridSizing();
        }
      } else {
        applyAndroidGridSizing();
        if (typeof onResize === "function") {
          onResize(nextMode);
        }
      }
    }, 100);
  };

  window.addEventListener("resize", handleResize, { passive: true });
  window.addEventListener("orientationchange", handleResize, { passive: true });
}
