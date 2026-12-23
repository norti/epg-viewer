import { state, invoke, listen, LOCALE_COMPARE_OPTIONS } from "./state.js";
import { t, getCurrentLang } from "./i18n.js";
import { isAndroid, setSyncWakeLock } from "./platform.js";
import { Countries } from "../utils/countries.js";
import {
  iconHtml,
  showConfirm,
  showAlert,
  updateAllFavBtnState,
  renderEmptySourcesState,
  escapeHtml,
} from "./ui.js";
import { fetchEPG, renderEPG, invalidateEpgSourceCache } from "./epg.js";
import {
  loadChannelOrderSourcesDropdown,
  renderChannelOrderList,
  invalidateChannelOrderCache,
} from "./channels.js";
import { populateFavoritesSourceFilter } from "./favorites.js";
import { syncMobileSourceDropdown } from "../mobile/mobile-shell.js";

let isAddSourcePanelOpen = false;
let editingSourceId = null;
const sourceProgressText = new Map();

export function formatSourceOffsetBadge(timeOffset) {
  const num = Number(timeOffset) || 0;
  const offset = `${num >= 0 ? "+" : ""}${num}`;
  return t("source_offset_badge", { offset });
}

function formatSourceUpdateInfoHtml(src) {
  const isDeleting = state.deletingSources.has(src.id);
  const isDownloading = state.downloadingSources.has(src.id);
  if (isDeleting) {
    return `<span class="source-deleting-status"><span class="spinner-small"></span><span>${escapeHtml(t("status_deleting_source_db"))}</span></span>`;
  }
  if (isDownloading) {
    const liveText = sourceProgressText.get(src.id) || t("status_updating");
    return `${escapeHtml(t("last_updated"))} <span class="source-updating-status">${escapeHtml(liveText)}</span>`;
  }
  const dateText = src.lastDownloaded
    ? new Date(src.lastDownloaded).toLocaleString(
        getCurrentLang() === "english" ? "en-US" : "hu-HU",
      )
    : t("never_updated");
  return `${escapeHtml(t("last_updated"))} ${escapeHtml(dateText)}`;
}

function syncAddSourceToggleUi() {
  const panel = document.getElementById("sourceAddPanel");
  const toggleBtn = document.getElementById("toggleAddSourceBtn");
  if (panel) {
    panel.classList.toggle("u-hidden", !isAddSourcePanelOpen);
    panel.hidden = !isAddSourcePanelOpen;
  }
  if (toggleBtn) {
    toggleBtn.classList.toggle("is-open", isAddSourcePanelOpen);
    toggleBtn.setAttribute("aria-expanded", String(isAddSourcePanelOpen));
    const titleKey = isAddSourcePanelOpen
      ? "btn_add_source_close_title"
      : "btn_add_source_open_title";
    toggleBtn.setAttribute("data-i18n-title", titleKey);
    toggleBtn.setAttribute("data-i18n-aria-label", titleKey);
    const label = t(titleKey);
    toggleBtn.title = label;
    toggleBtn.setAttribute("aria-label", label);
    const iconEl = toggleBtn.querySelector(".toggle-add-source-icon");
    const iconName = isAddSourcePanelOpen ? "minus" : "plus";
    if (iconEl) {
      iconEl.setAttribute("data-icon", iconName);
      iconEl.innerHTML = iconHtml(iconName, 16);
    }
  }
}

export function setAddSourcePanelOpen(open, options = {}) {
  isAddSourcePanelOpen = Boolean(open);
  syncAddSourceToggleUi();
  if (isAddSourcePanelOpen && options.focus) {
    requestAnimationFrame(() => {
      document.getElementById("sourceNameInput")?.focus();
    });
  }
}

function syncSourcesToolbarBusyUi() {
  const busy = state.deletingSources.size > 0 || state.isUpdatingAllSources;
  const updateAllBtnEl = document.getElementById("updateAllSourcesBtn");
  if (updateAllBtnEl) {
    updateAllBtnEl.disabled = busy;
  }
  const clearDbBtnEl = document.getElementById("clearDbBtn");
  if (clearDbBtnEl) {
    clearDbBtnEl.disabled = busy;
  }
  const sortAzBtnEl = document.getElementById("sortSourcesAzBtn");
  if (sortAzBtnEl) {
    sortAzBtnEl.disabled = busy;
  }
  const saveSourceBtnEl = document.getElementById("saveSourceBtn");
  if (saveSourceBtnEl) {
    saveSourceBtnEl.disabled = busy;
  }
}

function closeInlineEditInDom() {
  document.querySelectorAll(".source-item.is-editing").forEach((el) => {
    el.classList.remove("is-editing");
    const editBtn = el.querySelector(".btn-source-edit");
    if (editBtn) {
      editBtn.classList.remove("active");
      editBtn.setAttribute("aria-expanded", "false");
    }
    el.querySelector(".source-inline-edit-form")?.remove();
  });
}

function buildInlineEditForm(src) {
  const form = document.createElement("form");
  form.className = "source-inline-edit-form";
  form.noValidate = true;

  const uid = `src_edit_${src.id.replace(/[^a-zA-Z0-9_-]/g, "_")}`;
  const countrySelectId = `${uid}_country`;
  const offsetInputId = `${uid}_offset`;

  form.innerHTML = `
    <div class="source-input-row">
      <input
        type="text"
        class="source-edit-name"
        name="sourceName"
        placeholder="${escapeHtml(t("source_name_placeholder"))}"
        aria-label="${escapeHtml(t("source_name_placeholder"))}"
        autocomplete="off"
      />
      <input
        type="url"
        class="source-edit-url"
        name="sourceUrl"
        placeholder="${escapeHtml(t("source_url_placeholder"))}"
        aria-label="${escapeHtml(t("source_url_placeholder"))}"
        inputmode="url"
        autocomplete="off"
        autocorrect="off"
        autocapitalize="none"
        spellcheck="false"
      />
    </div>
    <div class="source-options-row">
      <div class="source-field-group">
        <label class="settings-label" for="${countrySelectId}">${escapeHtml(t("source_lang_code"))}</label>
        <select id="${countrySelectId}" class="source-edit-country" name="sourceCountry"></select>
      </div>
      <div class="source-field-group">
        <label class="settings-label" for="${offsetInputId}">${escapeHtml(t("source_offset"))}</label>
        <input
          type="number"
          id="${offsetInputId}"
          class="source-edit-offset"
          name="sourceOffset"
          placeholder="0"
          title="${escapeHtml(t("source_offset_title"))}"
          min="-24"
          max="24"
        />
        <span class="source-offset-hint">${escapeHtml(t("source_offset_unit"))}</span>
      </div>
      <div class="source-form-actions">
        <button type="submit" class="btn btn-green btn-source-inline-save">${escapeHtml(t("btn_save_source"))}</button>
        <button type="button" class="btn btn-red btn-icon-only btn-source-inline-cancel" title="${escapeHtml(t("btn_cancel"))}" aria-label="${escapeHtml(t("btn_cancel"))}">${iconHtml("x", 15)}</button>
      </div>
    </div>
  `;

  const nameInput = form.querySelector(".source-edit-name");
  const urlInput = form.querySelector(".source-edit-url");
  const countrySelect = form.querySelector(".source-edit-country");
  const offsetInput = form.querySelector(".source-edit-offset");
  const cancelBtn = form.querySelector(".btn-source-inline-cancel");

  if (nameInput) nameInput.value = src.name || "";
  if (urlInput) urlInput.value = src.url || "";
  if (countrySelect) {
    const normalizedCountry = Countries.normalizeCode(src.countryCode);
    Countries.populateSelect(countrySelect, {
      format: "source",
      selected: normalizedCountry,
    });
  }
  if (offsetInput) offsetInput.value = String(src.timeOffset || 0);

  if (cancelBtn) {
    cancelBtn.onclick = () => {
      editingSourceId = null;
      closeInlineEditInDom();
    };
  }

  form.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !e.isComposing) {
      e.preventDefault();
      e.stopPropagation();
      editingSourceId = null;
      closeInlineEditInDom();
    }
  });

  form.onsubmit = async (e) => {
    e.preventDefault();
    await saveSourceData({
      id: src.id,
      name: nameInput ? nameInput.value.trim() : "",
      url: urlInput ? urlInput.value.trim() : "",
      countryCode: countrySelect ? countrySelect.value : "HU",
      rawOffset: parseInt(offsetInput ? offsetInput.value : "0", 10),
      isNew: false,
    });
  };

  return form;
}

async function saveSourceData({
  id,
  name,
  url,
  countryCode,
  rawOffset,
  isNew,
}) {
  if (state.isUpdatingAllSources || state.deletingSources.size > 0) return false;

  const timeOffset = Number.isNaN(rawOffset)
    ? 0
    : Math.max(-24, Math.min(24, rawOffset));

  if (!name || !url) {
    await showAlert(t("alert_warning_title"), t("alert_fill_fields"));
    return false;
  }
  if (!/^https?:\/\/\S+$/i.test(url)) {
    await showAlert(t("alert_warning_title"), t("err_invalid_url"));
    return false;
  }

  const sourceObj = {
    id: isNew ? "src_" + Date.now() : id,
    name,
    url,
    lastDownloaded: null,
    countryCode,
    timeOffset,
  };

  try {
    await invoke("save_source", { source: sourceObj });
    invalidateEpgSourceCache(sourceObj.id);
    if (isNew) {
      resetSourceForm();
      setAddSourcePanelOpen(false);
    } else {
      editingSourceId = null;
    }
    await refreshSourcesFromDb();

    if (!state.currentSourceId || (!isNew && sourceObj.id === state.currentSourceId)) {
      state.currentSourceId = sourceObj.id;
      const sourceSelect = document.getElementById("sourceSelect");
      if (sourceSelect) sourceSelect.value = state.currentSourceId;
      syncMobileSourceDropdown();
      await fetchEPG({ forceReload: true });
    } else if (!isNew && state.currentSourceId === "__ALL_FAVORITES__") {
      state.settingsEpgDirty = true;
    }
    return true;
  } catch (err) {
    await showAlert(t("alert_error_title"), String(err));
    return false;
  }
}

export function applySourcesUi() {
  invalidateChannelOrderCache();
  loadSourcesDropdown();
  loadChannelOrderSourcesDropdown();
  populateFavoritesSourceFilter();
  syncAddSourceToggleUi();
}

export async function refreshSourcesFromDb() {
  state.sources = await invoke("get_sources");
  applySourcesUi();
}

async function saveSourceOrderFromDom() {
  const sourcesList = document.getElementById("sourcesList");
  const sourceSelect = document.getElementById("sourceSelect");
  if (!sourcesList || !sourceSelect) return;

  const items = Array.from(sourcesList.querySelectorAll(".source-item"));
  const newOrder = items.map((el) => el.dataset.sourceId);
  // Update the in-memory sources array to match new order
  newOrder.forEach((id, idx) => {
    const src = state.sources.find((s) => s.id === id);
    if (src) src._sortPos = idx;
  });
  state.sources.sort((a, b) => (a._sortPos ?? 0) - (b._sortPos ?? 0));
  // Reload dropdown option order
  Array.from(sourceSelect.options).forEach((opt) => {
    if (opt.value !== "__ALL_FAVORITES__") opt.remove();
  });
  state.sources.forEach((s) => {
    const opt = document.createElement("option");
    opt.value = s.id;
    opt.textContent = `${s.name} [${s.countryCode || "HU"}]`;
    sourceSelect.appendChild(opt);
  });
  sourceSelect.value = state.currentSourceId;
  syncMobileSourceDropdown();
  // Renumber order-index badges
  items.forEach((el, i) => {
    const badge = el.querySelector(".source-order-index");
    if (badge) badge.textContent = i + 1;
  });
  await invoke("save_source_order", { order: newOrder });
  invalidateEpgSourceCache("__ALL_FAVORITES__");
  if (state.currentSourceId === "__ALL_FAVORITES__") {
    state.settingsEpgDirty = true;
  }
}

export function loadSourcesDropdown() {
  const sourceSelect = document.getElementById("sourceSelect");
  const sourcesList = document.getElementById("sourcesList");
  if (!sourceSelect || !sourcesList) return;
  sourceSelect.innerHTML = "";
  sourcesList.innerHTML = "";

  if (
    editingSourceId &&
    !state.sources.some((s) => s.id === editingSourceId)
  ) {
    editingSourceId = null;
  }

  if (state.sources.length > 0) {
    const allFavOpt = document.createElement("option");
    allFavOpt.value = "__ALL_FAVORITES__";
    allFavOpt.textContent = t("all_favorites_source");
    sourceSelect.appendChild(allFavOpt);
  }

  state.sources.forEach((s, idx) => {
    const opt = document.createElement("option");
    opt.value = s.id;
    opt.textContent = `${s.name} [${s.countryCode || "HU"}]`;
    sourceSelect.appendChild(opt);

    const isDownloading = state.downloadingSources.has(s.id);
    const isDeleting = state.deletingSources.has(s.id);
    const isUpdatingAll = state.isUpdatingAllSources;
    const isRowBusy = isDownloading || isDeleting || isUpdatingAll;
    const isEditing = !isRowBusy && editingSourceId === s.id;

    const allCount =
      s.channelCount !== undefined && s.channelCount !== null
        ? s.channelCount
        : 0;
    const favCount =
      s.favoriteCount !== undefined && s.favoriteCount !== null
        ? s.favoriteCount
        : 0;
    const hidCount =
      s.hiddenCount !== undefined && s.hiddenCount !== null ? s.hiddenCount : 0;

    const item = document.createElement("div");
    item.className = `source-item${isDeleting ? " is-deleting" : ""}${isEditing ? " is-editing" : ""}`;
    item.dataset.sourceId = s.id;
    item.innerHTML = `
                    <div class="source-row-header">
                        <div class="source-title-group">
                            <span class="source-drag-handle" title="${escapeHtml(t("sources_drag_hint"))}">${iconHtml("grip-vertical", 16)}</span>
                            <span class="source-order-index">${idx + 1}</span>
                            <strong class="source-name">${escapeHtml(s.name)} <span class="source-country-badge">${escapeHtml(s.countryCode || "HU")}</span> <span class="source-offset-badge">${escapeHtml(formatSourceOffsetBadge(s.timeOffset))}</span></strong>
                        </div>
                        <div class="source-header-actions">
                            <div class="source-reorder-btns">
                                <button type="button" class="btn-order-arrow btn-up" title="${escapeHtml(t("btn_move_up"))}"${isRowBusy ? " disabled" : ""}>${iconHtml("caret-up-filled", 13)}</button>
                                <button type="button" class="btn-order-arrow btn-down" title="${escapeHtml(t("btn_move_down"))}"${isRowBusy ? " disabled" : ""}>${iconHtml("caret-down-filled", 13)}</button>
                            </div>
                            <div class="source-actions">
                                <button type="button" class="btn btn-green btn-source-update"${isRowBusy ? " disabled" : ""}>${escapeHtml(isDownloading ? t("status_updating") : t("btn_update"))}</button>
                                <button type="button" class="btn btn-blue btn-source-edit${isEditing ? " active" : ""}" aria-expanded="${isEditing ? "true" : "false"}"${isRowBusy ? " disabled" : ""}>${escapeHtml(t("btn_edit"))}</button>
                                <button type="button" class="btn btn-red btn-source-delete"${isRowBusy ? " disabled" : ""}>${escapeHtml(isDeleting ? t("btn_deleting") : t("btn_delete"))}</button>
                            </div>
                        </div>
                    </div>
                    <div class="source-url-row u-hidden">
                        <div class="source-url"></div>
                    </div>
                    <div class="source-stats-row">
                        <span class="source-stat-badge source-stat-all">${escapeHtml(t("source_stat_all"))}: ${allCount}</span>
                        <span class="source-stat-badge source-stat-fav">${escapeHtml(t("source_stat_fav"))}: ${favCount}</span>
                        <span class="source-stat-badge source-stat-hid">${escapeHtml(t("source_stat_hid"))}: ${hidCount}</span>
                        <span class="source-update-info">${formatSourceUpdateInfoHtml(s)}</span>
                        <button type="button" class="btn-icon-only btn-toggle-source-url" title="${escapeHtml(t("source_toggle_url_title"))}" aria-label="${escapeHtml(t("source_toggle_url_title"))}">${iconHtml("eye", 14)}</button>
                    </div>
                `;

    if (isEditing) {
      item.appendChild(buildInlineEditForm(s));
    }

    const updateBtn = item.querySelector(".btn-source-update");
    if (updateBtn) updateBtn.onclick = () => downloadSource(s.id);

    const editBtn = item.querySelector(".btn-source-edit");
    if (editBtn) editBtn.onclick = () => editSource(s.id);

    const deleteBtn = item.querySelector(".btn-source-delete");
    if (deleteBtn) deleteBtn.onclick = () => deleteSource(s.id);

    const toggleUrlBtn = item.querySelector(".btn-toggle-source-url");
    const urlTextEl = item.querySelector(".source-url");
    const urlRowEl = item.querySelector(".source-url-row");
    if (toggleUrlBtn && urlTextEl && urlRowEl) {
      let urlVisible = false;
      toggleUrlBtn.onclick = () => {
        urlVisible = !urlVisible;
        urlTextEl.textContent = urlVisible ? s.url : "";
        urlTextEl.title = urlVisible ? s.url : "";
        urlRowEl.classList.toggle("u-hidden", !urlVisible);
        toggleUrlBtn.innerHTML = iconHtml(urlVisible ? "eye-off" : "eye", 14);
      };
    }

    // ▲ Up arrow
    item.querySelector(".btn-up").onclick = async () => {
      const prev = item.previousElementSibling;
      if (prev && prev.classList.contains("source-item")) {
        sourcesList.insertBefore(item, prev);
        await saveSourceOrderFromDom();
      }
    };

    // ▼ Down arrow
    item.querySelector(".btn-down").onclick = async () => {
      const next = item.nextElementSibling;
      if (next && next.classList.contains("source-item")) {
        sourcesList.insertBefore(next, item);
        await saveSourceOrderFromDom();
      }
    };

    // Drag-and-drop (disabled on Android Option A in favor of ↑ / ↓ buttons & smooth scroll)
    const handle = item.querySelector(".source-drag-handle");
    handle.addEventListener("pointerdown", (e) => {
      if (isAndroid() || e.button !== 0 || state.deletingSources.has(s.id)) return;
      item.classList.add("dragging");
      try {
        handle.setPointerCapture(e.pointerId);
      } catch (_) {}

      const onPointerMove = (moveEvent) => {
        const targetEl = document
          .elementFromPoint(moveEvent.clientX, moveEvent.clientY)
          ?.closest(".source-item");
        if (
          targetEl &&
          targetEl !== item &&
          targetEl.parentElement === sourcesList
        ) {
          const rect = targetEl.getBoundingClientRect();
          if (moveEvent.clientY < rect.top + rect.height / 2) {
            sourcesList.insertBefore(item, targetEl);
          } else {
            sourcesList.insertBefore(item, targetEl.nextSibling);
          }
        }
      };

      const onPointerUp = async (upEvent) => {
        document.removeEventListener("pointermove", onPointerMove);
        document.removeEventListener("pointerup", onPointerUp);
        document.removeEventListener("pointercancel", onPointerUp);
        try {
          handle.releasePointerCapture(upEvent.pointerId);
        } catch (_) {}
        item.classList.remove("dragging");
        await saveSourceOrderFromDom();
      };

      document.addEventListener("pointermove", onPointerMove);
      document.addEventListener("pointerup", onPointerUp);
      document.addEventListener("pointercancel", onPointerUp);
    });

    sourcesList.appendChild(item);
  });

  syncSourcesToolbarBusyUi();

  if (!state.currentSourceId && state.sources.length > 0) {
    state.currentSourceId = "__ALL_FAVORITES__";
  }
  sourceSelect.value = state.currentSourceId;
  syncMobileSourceDropdown();
  updateAllFavBtnState();

  sourceSelect.onchange = async (e) => {
    state.activeSingleChannelId = null;
    state.currentSourceId = e.target.value;
    syncMobileSourceDropdown();
    updateAllFavBtnState();
    try {
      await invoke("set_setting", {
        key: "current_source_id",
        value: state.currentSourceId,
      });
    } catch (err) {
      console.warn("[Sources] set_setting hiba:", err);
    }
    fetchEPG();
  };

  const allFavBtn = document.getElementById("allFavChannelsBtn");
  if (allFavBtn) {
    allFavBtn.onclick = () => toggleAllFavoritesView();
  }

  // A-Z sort button
  const sortAzBtn = document.getElementById("sortSourcesAzBtn");
  if (sortAzBtn) {
    sortAzBtn.onclick = async () => {
      if (state.isUpdatingAllSources || state.deletingSources.size > 0) return;
      const items = Array.from(sourcesList.querySelectorAll(".source-item"));
      if (items.length === 0) return;
      items.sort((a, b) => {
        const srcA =
          state.sources.find((s) => s.id === a.dataset.sourceId)?.name || "";
        const srcB =
          state.sources.find((s) => s.id === b.dataset.sourceId)?.name || "";
        return srcA.localeCompare(
          srcB,
          getCurrentLang() === "hungarian" ? "hu" : "en",
          LOCALE_COMPARE_OPTIONS,
        );
      });
      items.forEach((el) => {
        sourcesList.appendChild(el);
      });
      await saveSourceOrderFromDom();
    };
  }
}

function findSourceRowElement(sourceId) {
  const escaped =
    typeof CSS !== "undefined" && typeof CSS.escape === "function"
      ? CSS.escape(sourceId)
      : String(sourceId).replace(/(["\\])/g, "\\$1");
  return document.querySelector(`.source-item[data-source-id="${escaped}"]`);
}

function updateSourceRowUi(sourceId) {
  const row = findSourceRowElement(sourceId);
  const src = state.sources.find((x) => x.id === sourceId);
  if (!row || !src) return;

  const isDownloading = state.downloadingSources.has(sourceId);
  const isDeleting = state.deletingSources.has(sourceId);
  const isRowBusy = isDownloading || isDeleting || state.isUpdatingAllSources;

  row.classList.toggle("is-deleting", isDeleting);

  const updBtn = row.querySelector(".btn-source-update");
  if (updBtn) {
    updBtn.disabled = isRowBusy;
    updBtn.textContent = isDownloading ? t("status_updating") : t("btn_update");
  }
  const delBtn = row.querySelector(".btn-source-delete");
  if (delBtn) {
    delBtn.disabled = isRowBusy;
    delBtn.textContent = isDeleting ? t("btn_deleting") : t("btn_delete");
  }
  row
    .querySelectorAll(".btn-order-arrow, .btn-source-edit")
    .forEach((b) => {
      b.disabled = isRowBusy;
    });

  const allCount =
    src.channelCount !== undefined && src.channelCount !== null
      ? src.channelCount
      : 0;
  const favCount =
    src.favoriteCount !== undefined && src.favoriteCount !== null
      ? src.favoriteCount
      : 0;
  const hidCount =
    src.hiddenCount !== undefined && src.hiddenCount !== null
      ? src.hiddenCount
      : 0;

  const allEl = row.querySelector(".source-stat-all");
  if (allEl) allEl.textContent = `${t("source_stat_all")}: ${allCount}`;
  const favEl = row.querySelector(".source-stat-fav");
  if (favEl) favEl.textContent = `${t("source_stat_fav")}: ${favCount}`;
  const hidEl = row.querySelector(".source-stat-hid");
  if (hidEl) hidEl.textContent = `${t("source_stat_hid")}: ${hidCount}`;

  const infoEl = row.querySelector(".source-update-info");
  if (infoEl) {
    infoEl.innerHTML = formatSourceUpdateInfoHtml(src);
  }
}

export async function downloadSource(id, options = {}) {
  const src = state.sources.find((s) => s.id === id);
  if (!src || state.downloadingSources.has(id) || state.deletingSources.has(id)) return false;

  if (editingSourceId === id) {
    editingSourceId = null;
    closeInlineEditInDom();
  }

  state.downloadingSources.add(id);
  sourceProgressText.delete(id);
  updateSourceRowUi(id);

  const statusEl = document.getElementById("status");
  if (statusEl) {
    statusEl.textContent = t("status_downloading", {
      name: src.name,
    });
  }
  try {
    await invoke("update_source_epg", { sourceId: src.id, url: src.url });
    state.downloadingSources.delete(id);
    sourceProgressText.delete(id);
    invalidateEpgSourceCache(id);
    await refreshSourcesFromDb();

    if (statusEl) statusEl.textContent = t("status_download_success");
    if (
      !options.skipFetch &&
      (id === state.currentSourceId ||
        state.currentSourceId === "__ALL_FAVORITES__")
    ) {
      await fetchEPG({ forceReload: true });
    }

    const dismissKey = `logo_prompt_dismissed_${id}`;
    if (
      !options.skipPrompt &&
      !state.isUpdatingAllSources &&
      state.settings?.[dismissKey] !== "1"
    ) {
      try {
        const logoStats = await invoke("get_channel_logo_stats", {
          sourceId: id,
        });
        const missingCnt = Number(logoStats?.missingLogoCount) || 0;
        const uncachedCnt =
          Number(logoStats?.retryableUncachedCount ?? logoStats?.uncachedLogoCount) || 0;
        if (missingCnt > 0 || uncachedCnt > 0) {
          const accepted = await showConfirm(
            t("logo_prompt_title"),
            t("logo_prompt_message", {
              name: src.name,
              uncached: uncachedCnt,
              missing: missingCnt,
            }),
          );
          if (accepted) {
            const settingsOverlay = document.getElementById("settingsOverlay");
            if (settingsOverlay) settingsOverlay.classList.add("active");
            const tabBtn = document.querySelector(
              '.settings-nav-item[data-tab="logos"]',
            );
            tabBtn?.click();
            const logoSelect = document.getElementById("logoSourceSelect");
            if (
              logoSelect &&
              Array.from(logoSelect.options).some((o) => o.value === id)
            ) {
              logoSelect.value = id;
              logoSelect.dispatchEvent(new Event("change"));
            }
          } else {
            if (state.settings) state.settings[dismissKey] = "1";
            invoke("set_setting", { key: dismissKey, value: "1" }).catch(
              () => {},
            );
          }
        }
      } catch (_) {
        // Ignore logo stats failure after successful EPG download
      }
    }

    return true;
  } catch (err) {
    state.downloadingSources.delete(id);
    sourceProgressText.delete(id);
    await refreshSourcesFromDb();
    console.error(err);
    await showAlert(
      t("alert_error_title"),
      t("status_download_error") + ": " + err,
    );
    if (statusEl) statusEl.textContent = t("status_download_error");
    return false;
  }
}

export async function toggleAllFavoritesView() {
  const sourceSelect = document.getElementById("sourceSelect");
  state.activeSingleChannelId = null;
  if (state.currentSourceId === "__ALL_FAVORITES__") {
    if (state.sources.length > 0) {
      state.currentSourceId = state.sources[0].id;
    }
  } else {
    state.currentSourceId = "__ALL_FAVORITES__";
  }
  if (sourceSelect) sourceSelect.value = state.currentSourceId;
  syncMobileSourceDropdown();
  updateAllFavBtnState();
  try {
    await invoke("set_setting", {
      key: "current_source_id",
      value: state.currentSourceId,
    });
  } catch (err) {
    console.warn("[Sources] set_setting hiba:", err);
  }
  fetchEPG();
}

export async function updateAllSources() {
  if (state.isUpdatingAllSources || state.deletingSources.size > 0) return;
  if (!state.sources || state.sources.length === 0) {
    await showAlert(t("alert_warning_title"), t("no_sources_to_update"));
    return;
  }

  state.isUpdatingAllSources = true;
  if (editingSourceId) {
    editingSourceId = null;
    closeInlineEditInDom();
  }
  if (isAndroid()) {
    setSyncWakeLock(true).catch(() => {});
  }
  const btn = document.getElementById("updateAllSourcesBtn");

  const sourcesToUpdate = [...state.sources];
  syncSourcesToolbarBusyUi();
  sourcesToUpdate.forEach((s) => updateSourceRowUi(s.id));

  let updatedCount = 0;
  let hasErrors = false;

  try {
    for (let i = 0; i < sourcesToUpdate.length; i++) {
      const s = sourcesToUpdate[i];
      const progressLabel = `${t("btn_update_all_progress")} (${i + 1}/${sourcesToUpdate.length}): ${s.name}...`;
      if (btn) btn.textContent = progressLabel;
      const statusEl = document.getElementById("status");
      if (statusEl) {
        statusEl.textContent = t("status_downloading", {
          name: s.name,
        });
      }

      state.downloadingSources.add(s.id);
      sourceProgressText.delete(s.id);
      updateSourceRowUi(s.id);

      try {
        await invoke("update_source_epg", { sourceId: s.id, url: s.url });
        updatedCount++;
        invalidateEpgSourceCache(s.id);
      } catch (err) {
        console.error(`Hiba a(z) ${s.name} forrás frissítésekor:`, err);
        hasErrors = true;
      } finally {
        state.downloadingSources.delete(s.id);
        sourceProgressText.delete(s.id);
        try {
          state.sources = await invoke("get_sources");
        } catch (_) {}
        updateSourceRowUi(s.id);
      }
    }
  } finally {
    state.isUpdatingAllSources = false;
    if (btn) btn.textContent = t("btn_update_all");
    syncSourcesToolbarBusyUi();
    if (isAndroid()) {
      setSyncWakeLock(false).catch(() => {});
    }
  }

  await refreshSourcesFromDb();
  invalidateEpgSourceCache();

  const statusEl = document.getElementById("status");
  if (hasErrors) {
    if (statusEl) statusEl.textContent = t("status_download_error");
    await showAlert(
      t("alert_error_title"),
      t("status_update_all_done_errors", {
        count: updatedCount,
        total: sourcesToUpdate.length,
      }),
    );
  } else {
    if (statusEl) statusEl.textContent = t("status_download_success");
  }

  if (state.currentSourceId) {
    await fetchEPG({ forceReload: true });
  }
}

function resetSourceForm() {
  const nameInput = document.getElementById("sourceNameInput");
  const urlInput = document.getElementById("sourceUrlInput");
  const countrySelect = document.getElementById("sourceCountrySelect");
  const offsetInput = document.getElementById("sourceOffsetInput");
  const saveBtn = document.getElementById("saveSourceBtn");

  if (nameInput) nameInput.value = "";
  if (urlInput) urlInput.value = "";
  if (countrySelect) countrySelect.value = "HU";
  if (offsetInput) offsetInput.value = "0";
  if (saveBtn) saveBtn.textContent = t("btn_save_source");
}

export function editSource(id) {
  if (
    state.isUpdatingAllSources ||
    state.downloadingSources.has(id) ||
    state.deletingSources.has(id)
  ) {
    return;
  }

  if (editingSourceId === id) {
    editingSourceId = null;
    closeInlineEditInDom();
    return;
  }

  const src = state.sources.find((s) => s.id === id);
  if (!src) return;

  closeInlineEditInDom();
  editingSourceId = id;

  const row = findSourceRowElement(id);
  if (!row) {
    loadSourcesDropdown();
    return;
  }

  row.classList.add("is-editing");
  const editBtn = row.querySelector(".btn-source-edit");
  if (editBtn) {
    editBtn.classList.add("active");
    editBtn.setAttribute("aria-expanded", "true");
  }

  const form = buildInlineEditForm(src);
  row.appendChild(form);

  if (typeof row.scrollIntoView === "function") {
    row.scrollIntoView({ behavior: "smooth", block: "nearest" });
  }
  const nameInput = form.querySelector(".source-edit-name");
  if (nameInput && typeof nameInput.focus === "function") {
    nameInput.focus();
  }
}

export async function deleteSource(id) {
  if (
    state.deletingSources.has(id) ||
    state.downloadingSources.has(id) ||
    state.isUpdatingAllSources
  ) {
    return;
  }

  const confirmed = await showConfirm(
    t("confirm_delete_source_title"),
    t("confirm_delete_source"),
  );
  if (!confirmed) return;

  const srcName = state.sources.find((s) => s.id === id)?.name || id;
  const statusEl = document.getElementById("status");
  if (editingSourceId === id) {
    editingSourceId = null;
  }
  state.deletingSources.add(id);
  loadSourcesDropdown();
  if (statusEl) {
    statusEl.textContent = t("status_deleting_source_bar", { name: srcName });
  }
  if (isAndroid()) {
    setSyncWakeLock(true).catch(() => {});
  }

  try {
    await invoke("delete_source", { sourceId: id });
    state.deletingSources.delete(id);
    invalidateEpgSourceCache(id);
    await refreshSourcesFromDb();

    if (state.sources.length === 0) {
      state.currentSourceId = "";
      await invoke("set_setting", {
        key: "current_source_id",
        value: "",
      });
      updateAllFavBtnState();
    } else if (state.currentSourceId === id) {
      state.currentSourceId = "__ALL_FAVORITES__";
      await invoke("set_setting", {
        key: "current_source_id",
        value: state.currentSourceId,
      });
    }

    loadSourcesDropdown();
    if (state.currentSourceId) {
      await fetchEPG();
    } else {
      state.epgData = { channels: [], programmes: [] };
      renderEmptySourcesState();
    }
    if (statusEl) statusEl.textContent = t("status_ready");
  } catch (err) {
    state.deletingSources.delete(id);
    loadSourcesDropdown();
    if (statusEl) statusEl.textContent = t("status_error");
    console.error(err);
    await showAlert(t("alert_error_title"), err);
  } finally {
    if (state.deletingSources.has(id)) {
      state.deletingSources.delete(id);
      loadSourcesDropdown();
    }
    if (isAndroid()) {
      setSyncWakeLock(false).catch(() => {});
    }
  }
}

export function handleEpgImportProgress(payload) {
  if (!payload) return;
  const phase = payload.phase || payload.stage;
  let progressText = "";
  if (phase === "downloading") {
    const bytes = Number(payload.bytesDownloaded ?? payload.downloadedBytes) || 0;
    const mb = (bytes / 1048576).toFixed(1);
    progressText = t("epg_import_downloading", { mb });
  } else if (phase === "parsing") {
    const count = Number(payload.programmesParsed ?? payload.programmesCount) || 0;
    progressText = t("epg_import_parsing", { count });
  } else if (phase === "saving") {
    const count = Number(payload.programmesParsed ?? payload.programmesCount) || 0;
    progressText = t("epg_import_saving", { count });
  }
  if (!progressText) return;

  const statusEl = document.getElementById("status");
  if (statusEl) {
    statusEl.textContent = progressText;
  }

  const sourceId = payload.sourceId;
  if (sourceId && state.downloadingSources.has(sourceId)) {
    sourceProgressText.set(sourceId, progressText);
    const row = findSourceRowElement(sourceId);
    const infoEl = row?.querySelector(".source-update-info");
    if (infoEl) {
      infoEl.innerHTML = `${escapeHtml(t("last_updated"))} <span class="source-updating-status">${escapeHtml(progressText)}</span>`;
    }
  }
}

let epgImportProgressBound = false;

export function initSources() {
  if (!epgImportProgressBound) {
    epgImportProgressBound = true;
    listen("epg-import-progress", (event) => {
      handleEpgImportProgress(event?.payload);
    }).catch(() => {});
  }

  syncAddSourceToggleUi();

  const toggleAddBtn = document.getElementById("toggleAddSourceBtn");
  if (toggleAddBtn) {
    toggleAddBtn.onclick = () => {
      setAddSourcePanelOpen(!isAddSourcePanelOpen, {
        focus: !isAddSourcePanelOpen,
      });
    };
  }

  const updateAllBtn = document.getElementById("updateAllSourcesBtn");
  if (updateAllBtn) {
    updateAllBtn.onclick = () => updateAllSources();
  }

  const clearDbBtn = document.getElementById("clearDbBtn");
  if (clearDbBtn) {
    clearDbBtn.onclick = async () => {
      const confirmed = await showConfirm(
        t("confirm_clear_db_title"),
        t("confirm_clear_db"),
      );
      if (!confirmed) return;

      try {
        state.activeSingleChannelId = null;
        await invoke("clear_entire_database");
        invalidateEpgSourceCache();
        await refreshSourcesFromDb();
        state.epgData = { channels: [], programmes: [] };
        renderEPG();
        renderChannelOrderList();
        await showAlert(t("alert_success_title"), t("alert_db_cleared"));
      } catch (err) {
        console.error(err);
        await showAlert(t("alert_error_title"), err);
      }
    };
  }

  const handleAddSubmit = async (e) => {
    if (e) e.preventDefault();
    const nameInput = document.getElementById("sourceNameInput");
    const urlInput = document.getElementById("sourceUrlInput");
    const countrySelect = document.getElementById("sourceCountrySelect");
    const offsetInput = document.getElementById("sourceOffsetInput");

    await saveSourceData({
      id: "",
      name: nameInput ? nameInput.value.trim() : "",
      url: urlInput ? urlInput.value.trim() : "",
      countryCode: countrySelect ? countrySelect.value : "HU",
      rawOffset: parseInt(offsetInput ? offsetInput.value : "0", 10),
      isNew: true,
    });
  };

  const addPanelForm = document.getElementById("sourceAddPanel");
  if (addPanelForm) {
    addPanelForm.onsubmit = handleAddSubmit;
  } else {
    const saveBtn = document.getElementById("saveSourceBtn");
    if (saveBtn) saveBtn.onclick = handleAddSubmit;
  }
}
