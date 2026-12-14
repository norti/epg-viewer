import { state, invoke } from "../application/state.js";
import { t } from "../application/i18n.js";
import {
  iconHtml,
  appendSafeImage,
  escapeHtml,
  attachLiveSearchInput,
} from "../application/ui.js";
import { SearchUtils } from "../utils/search.js";
import { ensureChannelLogoCached } from "../application/channels.js";

let sheetState = {
  initialized: false,
  channels: [],
  filtered: [],
  activeChannelId: null,
  onSelect: null,
  searchCtrl: null,
  openSeq: 0,
  canvas: null,
  mounted: new Map(),
  rowHeight: 62,
  scrollBound: false,
  rafId: null,
};

function ensureSheetDom() {
  if (sheetState.initialized && document.getElementById("mobileChannelSheetOverlay")) {
    return;
  }

  const overlay = document.createElement("div");
  overlay.id = "mobileChannelSheetOverlay";
  overlay.className = "mobile-sheet-overlay";
  overlay.innerHTML = `
    <div class="mobile-sheet-panel" id="mobileChannelSheetPanel">
      <div class="mobile-sheet-handle"></div>
      <div class="mobile-sheet-header">
        <span class="mobile-sheet-title" id="mobileChannelSheetTitle"></span>
        <button type="button" class="mobile-sheet-close" id="mobileChannelSheetClose" aria-label="${escapeHtml(t("mobile_lightbox_close"))}" data-i18n-aria-label="mobile_lightbox_close">
          ${iconHtml("x", 18)}
        </button>
      </div>
      <div class="mobile-sheet-search-wrap">
        <div class="search-input-wrap">
          <input
            type="text"
            id="mobileChannelSheetSearch"
            autocomplete="off"
          />
          <button
            type="button"
            class="search-input-clear-btn u-hidden"
            id="mobileChannelSheetClear"
          >
            ${iconHtml("x", 14)}
          </button>
        </div>
      </div>
      <div class="mobile-sheet-list custom-scroll" id="mobileChannelSheetList"></div>
    </div>
  `;

  document.body.appendChild(overlay);

  overlay.addEventListener("click", (e) => {
    if (e.target === overlay) {
      closeMobileChannelSheet();
    }
  });

  document.getElementById("mobileChannelSheetClose").onclick = () => {
    closeMobileChannelSheet();
  };

  sheetState.searchCtrl = attachLiveSearchInput({
    input: document.getElementById("mobileChannelSheetSearch"),
    clearBtn: document.getElementById("mobileChannelSheetClear"),
    debounceMs: 120,
    onFilter: () => renderSheetList(),
  });

  refreshChannelSheetLabels();
  sheetState.initialized = true;
}

export function refreshChannelSheetLabels() {
  const titleEl = document.getElementById("mobileChannelSheetTitle");
  if (titleEl) titleEl.textContent = t("mobile_channel_sheet_title");
  const searchEl = document.getElementById("mobileChannelSheetSearch");
  if (searchEl) searchEl.placeholder = t("mobile_channel_search_placeholder");
  const clearEl = document.getElementById("mobileChannelSheetClear");
  if (clearEl) clearEl.title = t("clear_search");
}

function formatNowTimeRange(ch) {
  if (!ch.nowStartTs || !ch.nowStopTs) return "";
  const fmt = (ts) => {
    const d = new Date(ts * 1000);
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  };
  return `${fmt(ch.nowStartTs)}–${fmt(ch.nowStopTs)}`;
}

function updateSheetVirtualWindow() {
  const listEl = document.getElementById("mobileChannelSheetList");
  if (!listEl || !sheetState.canvas) return;

  const filtered = sheetState.filtered;
  const total = filtered.length;
  if (total === 0) return;

  const rowH = sheetState.rowHeight;
  const scrollTop = listEl.scrollTop || 0;
  const viewH = listEl.clientHeight || 500;
  const OVERSCAN = 6;

  const startIdx = Math.max(0, Math.floor(scrollTop / rowH) - OVERSCAN);
  const endIdx = Math.min(total - 1, Math.floor((scrollTop + viewH) / rowH) + OVERSCAN);

  const keepIdxById = new Map();
  for (let i = startIdx; i <= endIdx; i++) {
    keepIdxById.set(filtered[i].id, i);
  }

  for (const [id, el] of sheetState.mounted.entries()) {
    if (!keepIdxById.has(id)) {
      el.remove();
      sheetState.mounted.delete(id);
    }
  }

  const isAllFav = state.currentSourceId === "__ALL_FAVORITES__";
  const frag = document.createDocumentFragment();

  for (const [id, idx] of keepIdxById.entries()) {
    let row = sheetState.mounted.get(id);
    if (!row) {
      const ch = filtered[idx];
      row = document.createElement("button");
      row.type = "button";
      row.className = `mobile-channel-row${ch.id === sheetState.activeChannelId ? " active" : ""}`;
      row.dataset.channelId = ch.id;
      row.style.position = "absolute";
      row.style.left = "0";
      row.style.right = "0";
      row.style.top = `${idx * rowH}px`;

      const logoWrap = document.createElement("div");
      logoWrap.className = "mobile-channel-row-logo";
      const mountRowLogo = (src) => {
        logoWrap.innerHTML = "";
        const img = appendSafeImage(logoWrap, src, {
          className: "mobile-channel-row-img",
        });
        if (!img) {
          logoWrap.innerHTML = iconHtml("device-tv", 20);
          return;
        }
        img.onerror = () => {
          img.onerror = null;
          logoWrap.innerHTML = iconHtml("device-tv", 20);
          if (!ch._logoRetried) {
            ch._logoRetried = true;
            ch.cachedIcon = null;
            ensureChannelLogoCached(
              ch,
              (freshSrc) => {
                if (logoWrap.isConnected && freshSrc) {
                  mountRowLogo(freshSrc);
                }
              },
              { forceRetry: true },
            );
          }
        };
      };
      const logoSrc = ch.cachedIcon || "";
      if (logoSrc) {
        mountRowLogo(logoSrc);
      } else {
        logoWrap.innerHTML = iconHtml("device-tv", 20);
        ensureChannelLogoCached(ch, (cachedSrc) => {
          if (logoWrap.isConnected && cachedSrc) {
            mountRowLogo(cachedSrc);
          }
        });
      }

      const body = document.createElement("div");
      body.className = "mobile-channel-row-body";

      const topLine = document.createElement("div");
      topLine.className = "mobile-channel-row-top";

      const nameEl = document.createElement("span");
      nameEl.className = "mobile-channel-row-name";
      nameEl.textContent = ch.name;
      topLine.appendChild(nameEl);

      if (isAllFav && ch.sourceName) {
        const srcBadge = document.createElement("span");
        srcBadge.className = "mobile-source-pill";
        srcBadge.textContent = ch.sourceName;
        topLine.appendChild(srcBadge);
      }

      if (ch.isFavorite) {
        const starEl = document.createElement("span");
        starEl.className = "mobile-channel-row-star";
        starEl.innerHTML = iconHtml("star-filled", 14);
        topLine.appendChild(starEl);
      }

      const nowLine = document.createElement("div");
      nowLine.className = "mobile-channel-row-now";
      if (ch.nowTitle) {
        const timeRange = formatNowTimeRange(ch);
        nowLine.innerHTML = `${timeRange ? `<span class="mobile-channel-now-time">${escapeHtml(timeRange)}</span> ` : ""}<span class="mobile-channel-now-title">${escapeHtml(ch.nowTitle)}</span>`;
      } else {
        nowLine.classList.add("is-empty");
        nowLine.textContent = t("mobile_no_now_playing");
      }

      body.appendChild(topLine);
      body.appendChild(nowLine);
      row.appendChild(logoWrap);
      row.appendChild(body);

      row.onclick = () => {
        const cb = sheetState.onSelect;
        closeMobileChannelSheet();
        cb?.(ch.id);
      };

      sheetState.mounted.set(id, row);
      frag.appendChild(row);
    }
  }

  if (frag.childNodes.length > 0) {
    sheetState.canvas.appendChild(frag);
  }
}

function renderSheetList({ scrollToActive = false } = {}) {
  const listEl = document.getElementById("mobileChannelSheetList");
  if (!listEl) return;
  const prevScrollTop = scrollToActive ? 0 : listEl.scrollTop;

  const query = (sheetState.searchCtrl?.getValue() || "").trim();
  const visibleChannels = sheetState.channels.filter((c) => !c.isHidden);
  const prepared = query ? SearchUtils.prepareQuery(query) : null;

  for (const ch of visibleChannels) {
    if (ch._normName === undefined) {
      ch._normName = SearchUtils.normalizeText(ch.name || "");
      ch._normOrig = ch.originalName ? SearchUtils.normalizeText(ch.originalName) : "";
      ch._normNow = ch.nowTitle ? SearchUtils.normalizeText(ch.nowTitle) : "";
    }
  }

  const filtered = prepared
    ? visibleChannels.filter(
        (c) =>
          SearchUtils.matchPrepared(c._normName, prepared) ||
          (c._normOrig && SearchUtils.matchPrepared(c._normOrig, prepared)) ||
          (c._normNow && SearchUtils.matchPrepared(c._normNow, prepared)),
      )
    : visibleChannels;

  sheetState.filtered = filtered;
  sheetState.mounted.clear();
  sheetState.canvas = null;
  listEl.innerHTML = "";

  if (filtered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "mobile-sheet-empty";
    empty.textContent = t("mobile_search_no_results");
    listEl.appendChild(empty);
    return;
  }

  const canvas = document.createElement("div");
  canvas.className = "mobile-sheet-virtual-canvas";
  canvas.style.position = "relative";
  canvas.style.height = `${filtered.length * sheetState.rowHeight}px`;
  sheetState.canvas = canvas;
  listEl.appendChild(canvas);

  if (!sheetState.scrollBound) {
    sheetState.scrollBound = true;
    listEl.addEventListener("scroll", () => {
      if (sheetState.rafId !== null) return;
      sheetState.rafId = requestAnimationFrame(() => {
        sheetState.rafId = null;
        updateSheetVirtualWindow();
      });
    });
  }

  updateSheetVirtualWindow();

  if (scrollToActive) {
    const activeIdx = filtered.findIndex((c) => c.id === sheetState.activeChannelId);
    if (activeIdx !== -1) {
      listEl.scrollTop = Math.max(0, activeIdx * sheetState.rowHeight - 160);
      updateSheetVirtualWindow();
    }
  } else if (prevScrollTop > 0) {
    listEl.scrollTop = prevScrollTop;
    updateSheetVirtualWindow();
  }
}

export async function openMobileChannelSheet({
  channels = [],
  activeChannelId = null,
  onSelect,
}) {
  ensureSheetDom();
  refreshChannelSheetLabels();

  const seq = ++sheetState.openSeq;
  sheetState.channels = channels;
  sheetState.activeChannelId = activeChannelId;
  sheetState.onSelect = onSelect;
  sheetState.searchCtrl?.clear();

  const overlay = document.getElementById("mobileChannelSheetOverlay");
  overlay.classList.add("active");
  renderSheetList({ scrollToActive: true });

  requestAnimationFrame(() => {
    const activeRow = document.querySelector(
      "#mobileChannelSheetList .mobile-channel-row.active",
    );
    activeRow?.scrollIntoView({ block: "center" });
  });

  if (state.currentSourceId) {
    try {
      const fresh = await invoke("get_source_channels_with_now", {
        sourceId: state.currentSourceId,
      });
      if (seq === sheetState.openSeq && isMobileChannelSheetOpen() && Array.isArray(fresh)) {
        sheetState.channels = fresh;
        renderSheetList({ scrollToActive: false });
      }
    } catch (_) {
      // Keep already rendered channels if refresh fails
    }
  }
}

export function closeMobileChannelSheet() {
  sheetState.openSeq++;
  document.getElementById("mobileChannelSheetOverlay")?.classList.remove("active");
}

export function isMobileChannelSheetOpen() {
  const el = document.getElementById("mobileChannelSheetOverlay");
  return !!(el && el.classList.contains("active"));
}
