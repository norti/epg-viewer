import { state, invoke } from "../application/state.js";
import { t } from "../application/i18n.js";
import {
  iconHtml,
  appendSafeImage,
  escapeHtml,
  attachLiveSearchInput,
} from "../application/ui.js";
import { SearchUtils } from "../utils/search.js";

let sheetState = {
  initialized: false,
  channels: [],
  activeChannelId: null,
  onSelect: null,
  searchCtrl: null,
  openSeq: 0,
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
        <button type="button" class="mobile-sheet-close" id="mobileChannelSheetClose" aria-label="Close">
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

function renderSheetList() {
  const listEl = document.getElementById("mobileChannelSheetList");
  if (!listEl) return;

  const query = (sheetState.searchCtrl?.getValue() || "").trim();
  const visibleChannels = sheetState.channels.filter((c) => !c.isHidden);

  const filtered = query
    ? visibleChannels.filter(
        (c) =>
          SearchUtils.fuzzyMatch(c.name || "", query) ||
          SearchUtils.fuzzyMatch(c.originalName || "", query) ||
          SearchUtils.fuzzyMatch(c.nowTitle || "", query),
      )
    : visibleChannels;

  listEl.innerHTML = "";

  if (filtered.length === 0) {
    const empty = document.createElement("div");
    empty.className = "mobile-sheet-empty";
    empty.textContent = t("mobile_search_no_results");
    listEl.appendChild(empty);
    return;
  }

  const isAllFav = state.currentSourceId === "__ALL_FAVORITES__";
  const frag = document.createDocumentFragment();

  filtered.forEach((ch) => {
    const row = document.createElement("button");
    row.type = "button";
    row.className = `mobile-channel-row${ch.id === sheetState.activeChannelId ? " active" : ""}`;
    row.dataset.channelId = ch.id;

    const logoWrap = document.createElement("div");
    logoWrap.className = "mobile-channel-row-logo";
    const logoSrc =
      ch.cachedIcon || (ch.iconFailed ? "" : ch.customIcon || ch.icon || "");
    if (logoSrc) {
      const img = appendSafeImage(logoWrap, logoSrc, {
        className: "mobile-channel-row-img",
      });
      if (!img) {
        logoWrap.innerHTML = iconHtml("device-tv", 20);
      }
    } else {
      logoWrap.innerHTML = iconHtml("device-tv", 20);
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

    frag.appendChild(row);
  });

  listEl.appendChild(frag);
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
  renderSheetList();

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
        renderSheetList();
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
