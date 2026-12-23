import { state, invoke } from "./state.js";
import { t, getCurrentLang } from "./i18n.js";
import { Icons } from "../utils/icons.js";
import { Countries } from "../utils/countries.js";
import { SearchUtils } from "../utils/search.js";

export function iconHtml(name, size = 16) {
  return Icons.get(name, { size });
}

// ============================================================================
// Fuzzy Search & Diacritics Normalization Utilities (delegated to SearchUtils)
// ============================================================================

export function normalizeSearchText(str) {
  return SearchUtils.normalizeText(str);
}

export function levenshteinDistance(a, b) {
  return SearchUtils.damerauLevenshtein(a, b);
}

export function fuzzySearchMatch(target, query, options) {
  return SearchUtils.fuzzyMatch(target, query, options);
}

let dialogQueue = Promise.resolve();

function enqueueDialog(task) {
  const next = dialogQueue.then(task, task);
  dialogQueue = next.catch(() => {});
  return next;
}

export function showDialog({ title, message, isConfirm = false }) {
  return enqueueDialog(
    () =>
      new Promise((resolve) => {
        const titleEl = document.getElementById("customConfirmTitle");
        const msgEl = document.getElementById("customConfirmMessage");
        const overlay = document.getElementById("customConfirmOverlay");
        const okBtn = document.getElementById("customConfirmOkBtn");
        const cancelBtn = document.getElementById("customConfirmCancelBtn");
        const closeBtn = document.getElementById("customConfirmClose");

        if (titleEl) titleEl.textContent = title;
        if (msgEl) msgEl.textContent = message;

        if (isConfirm) {
          if (cancelBtn) {
            cancelBtn.classList.remove("u-hidden");
            cancelBtn.textContent = t("btn_cancel");
          }
        } else {
          if (cancelBtn) cancelBtn.classList.add("u-hidden");
        }
        if (okBtn) okBtn.textContent = t("btn_ok");

        const onKeyDown = (e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            cleanup(!isConfirm);
          } else if (e.key === "Enter") {
            e.preventDefault();
            cleanup(true);
          }
        };

        const cleanup = (result) => {
          document.removeEventListener("keydown", onKeyDown, true);
          if (overlay) overlay.classList.remove("active");
          if (okBtn) okBtn.onclick = null;
          if (cancelBtn) cancelBtn.onclick = null;
          if (closeBtn) closeBtn.onclick = null;
          resolve(result);
        };

        if (okBtn) okBtn.onclick = () => cleanup(true);
        if (cancelBtn) cancelBtn.onclick = () => cleanup(false);
        if (closeBtn) closeBtn.onclick = () => cleanup(!isConfirm);
        document.addEventListener("keydown", onKeyDown, true);

        if (overlay) overlay.classList.add("active");
        setTimeout(() => {
          okBtn?.focus?.();
        }, 40);
      }),
  );
}

export function showConfirm(title, message) {
  return showDialog({ title, message, isConfirm: true });
}

export function showAlert(title, message) {
  return showDialog({ title, message, isConfirm: false }).then(() => {});
}

export function showPrompt(title, message, defaultValue = "") {
  return enqueueDialog(
    () =>
      new Promise((resolve) => {
        document.getElementById("customPromptTitle").textContent = title;
        document.getElementById("customPromptMessage").textContent = message;
        const overlay = document.getElementById("customPromptOverlay");
        const input = document.getElementById("customPromptInput");
        const okBtn = document.getElementById("customPromptOkBtn");
        const cancelBtn = document.getElementById("customPromptCancelBtn");
        const closeBtn = document.getElementById("customPromptClose");

        input.value = defaultValue;
        okBtn.textContent = t("btn_ok");
        cancelBtn.textContent = t("btn_cancel");

        const cleanup = (val) => {
          overlay.classList.remove("active");
          okBtn.onclick = null;
          cancelBtn.onclick = null;
          closeBtn.onclick = null;
          input.onkeydown = null;
          resolve(val);
        };

        okBtn.onclick = () => cleanup(input.value.trim());
        cancelBtn.onclick = () => cleanup(null);
        closeBtn.onclick = () => cleanup(null);
        input.onkeydown = (e) => {
          if (e.key === "Enter") cleanup(input.value.trim());
          if (e.key === "Escape") cleanup(null);
        };

        overlay.classList.add("active");
        setTimeout(() => {
          input.focus();
          input.select();
        }, 60);
      }),
  );
}

export function showRestoreOptionsModal({
  mode = "full",
  sourceLabel = "",
  timestamp = "",
  clientName = "",
  counts = {},
} = {}) {
  return new Promise((resolve) => {
    const overlay = document.getElementById("restoreOptionsOverlay");
    const titleEl = document.getElementById("restoreOptionsTitle");
    const metaEl = document.getElementById("restoreOptionsMeta");
    const hintEl = document.getElementById("restoreOptionsHint");
    const listEl = document.getElementById("restoreOptionsList");
    const selectAllBtn = document.getElementById("restoreSelectAllBtn");
    const selectNoneBtn = document.getElementById("restoreSelectNoneBtn");
    const cancelBtn = document.getElementById("restoreOptionsCancelBtn");
    const closeBtn = document.getElementById("restoreOptionsClose");
    const confirmBtn = document.getElementById("restoreOptionsConfirmBtn");

    if (!overlay || !listEl || !confirmBtn) {
      resolve({
        sources: mode === "full",
        channelData: true,
        logoUrls: true,
        favoriteChannels: true,
        favoriteProgrammes: mode === "full",
        appSettings: mode === "full",
      });
      return;
    }

    if (titleEl) {
      titleEl.textContent =
        mode === "channels"
          ? t("restore_modal_title_channels")
          : t("restore_modal_title");
    }
    if (hintEl) hintEl.textContent = t("restore_modal_hint");
    if (selectAllBtn) selectAllBtn.textContent = t("restore_select_all");
    if (selectNoneBtn) selectNoneBtn.textContent = t("restore_select_none");
    if (cancelBtn) cancelBtn.textContent = t("btn_cancel");
    confirmBtn.textContent = t("restore_confirm_btn");

    if (metaEl) {
      const metaParts = [];
      if (sourceLabel) {
        metaParts.push(t("restore_meta_source", { source: sourceLabel }));
      }
      if (timestamp) {
        metaParts.push(t("restore_meta_date", { date: timestamp }));
      }
      if (clientName) {
        metaParts.push(t("restore_meta_client", { client: clientName }));
      }
      if (metaParts.length > 0) {
        metaEl.innerHTML = metaParts
          .map((p) => `<span class="restore-meta-chip">${escapeHtml(p)}</span>`)
          .join("");
        metaEl.classList.remove("u-hidden");
      } else {
        metaEl.innerHTML = "";
        metaEl.classList.add("u-hidden");
      }
    }

    const allCategories = [
      {
        key: "sources",
        title: t("restore_cat_sources_title"),
        desc: t("restore_cat_sources_desc"),
        count: Number(counts.sourcesCount) || 0,
        fullOnly: true,
      },
      {
        key: "channelData",
        title: t("restore_cat_channel_data_title"),
        desc: t("restore_cat_channel_data_desc"),
        count: Number(counts.channelDataCount) || 0,
        fullOnly: false,
      },
      {
        key: "logoUrls",
        title: t("restore_cat_logo_urls_title"),
        desc: t("restore_cat_logo_urls_desc"),
        count: Number(counts.logoUrlsCount) || 0,
        fullOnly: false,
      },
      {
        key: "favoriteChannels",
        title: t("restore_cat_fav_channels_title"),
        desc: t("restore_cat_fav_channels_desc"),
        count: Number(counts.favoriteChannelsCount) || 0,
        fullOnly: false,
      },
      {
        key: "favoriteProgrammes",
        title: t("restore_cat_fav_programmes_title"),
        desc: t("restore_cat_fav_programmes_desc"),
        count: Number(counts.favoriteProgrammesCount) || 0,
        fullOnly: true,
      },
      {
        key: "appSettings",
        title: t("restore_cat_app_settings_title"),
        desc: t("restore_cat_app_settings_desc"),
        count: Number(counts.appSettingsCount) || 0,
        fullOnly: true,
      },
    ];

    const visibleCategories =
      mode === "channels"
        ? allCategories.filter((c) => !c.fullOnly)
        : allCategories;
    const anyNonEmpty = visibleCategories.some((c) => c.count > 0);

    listEl.innerHTML = "";
    const checkboxByKey = new Map();

    for (const cat of visibleCategories) {
      const isEmpty = cat.count === 0;
      const defaultChecked = anyNonEmpty ? !isEmpty : true;
      const row = document.createElement("label");
      row.className = `restore-option-row${isEmpty ? " is-empty" : ""}`;
      row.innerHTML = `
        <input type="checkbox" class="restore-option-checkbox" data-key="${cat.key}" ${defaultChecked ? "checked" : ""} />
        <div class="restore-option-text">
          <div class="restore-option-top">
            <span class="restore-option-title">${escapeHtml(cat.title)}</span>
            <span class="restore-option-count">${escapeHtml(t("restore_count_badge", { count: cat.count }))}</span>
          </div>
          <div class="restore-option-desc">${escapeHtml(cat.desc)}</div>
        </div>
      `;
      const cb = row.querySelector(".restore-option-checkbox");
      checkboxByKey.set(cat.key, cb);
      listEl.appendChild(row);
    }

    const syncConfirmDisabled = () => {
      let anyChecked = false;
      for (const cb of checkboxByKey.values()) {
        if (cb.checked) {
          anyChecked = true;
          break;
        }
      }
      confirmBtn.disabled = !anyChecked;
    };

    for (const cb of checkboxByKey.values()) {
      cb.onchange = syncConfirmDisabled;
    }
    syncConfirmDisabled();

    const cleanup = (result) => {
      overlay.classList.remove("active");
      overlay.onclick = null;
      if (selectAllBtn) selectAllBtn.onclick = null;
      if (selectNoneBtn) selectNoneBtn.onclick = null;
      if (cancelBtn) cancelBtn.onclick = null;
      if (closeBtn) closeBtn.onclick = null;
      confirmBtn.onclick = null;
      document.removeEventListener("keydown", onKeyDown);
      resolve(result);
    };

    const onKeyDown = (e) => {
      if (e.key === "Escape") {
        cleanup(null);
      }
    };

    if (selectAllBtn) {
      selectAllBtn.onclick = () => {
        for (const cb of checkboxByKey.values()) cb.checked = true;
        syncConfirmDisabled();
      };
    }
    if (selectNoneBtn) {
      selectNoneBtn.onclick = () => {
        for (const cb of checkboxByKey.values()) cb.checked = false;
        syncConfirmDisabled();
      };
    }
    if (cancelBtn) cancelBtn.onclick = () => cleanup(null);
    if (closeBtn) closeBtn.onclick = () => cleanup(null);
    overlay.onclick = (e) => {
      if (e.target === overlay) cleanup(null);
    };
    confirmBtn.onclick = () => {
      const getVal = (k) => !!checkboxByKey.get(k)?.checked;
      cleanup({
        sources: mode === "full" ? getVal("sources") : false,
        channelData: getVal("channelData"),
        logoUrls: getVal("logoUrls"),
        favoriteChannels: getVal("favoriteChannels"),
        favoriteProgrammes: mode === "full" ? getVal("favoriteProgrammes") : false,
        appSettings: mode === "full" ? getVal("appSettings") : false,
      });
    };

    document.addEventListener("keydown", onKeyDown);
    overlay.classList.add("active");
  });
}

export async function openLogoSearchModal(channelName, countryCode = "HU") {
  const modal = document.getElementById("logoSearchModal");
  const closeBtn = document.getElementById("logoSearchClose");
  const input = document.getElementById("logoSearchInput");
  const countrySelect = document.getElementById("logoSearchCountrySelect");
  const execBtn = document.getElementById("logoSearchExecBtn");
  const statusEl = document.getElementById("logoSearchStatus");
  const gridEl = document.getElementById("logoSearchResultsGrid");

  modal.classList.remove("u-hidden");
  modal.classList.add("active");

  let initialQuery = channelName || "";
  try {
    const [cleaned] = await invoke("clean_and_slugify_channel", { name: initialQuery });
    if (cleaned) initialQuery = cleaned;
  } catch (_) {
    // fallback: use raw name
  }

  input.value = initialQuery;
  Countries.populateSelect(countrySelect, {
    format: "search",
    selected: countryCode || "HU",
  });

  let logoSearchSeq = 0;

  return new Promise((resolve) => {
    const doSearch = async () => {
      const q = input.value.trim();
      const c = countrySelect.value;
      if (!q) return;

      const seq = ++logoSearchSeq;
      statusEl.classList.remove("u-hidden");
      statusEl.textContent = t("logo_search_searching");
      gridEl.innerHTML = "";
      execBtn.disabled = true;

      try {
        const results = await invoke("search_channel_logos", {
          query: q,
          countryCode: c,
        });
        if (seq !== logoSearchSeq) return;

        statusEl.classList.add("u-hidden");
        execBtn.disabled = false;

        if (!results || results.length === 0) {
          statusEl.classList.remove("u-hidden");
          statusEl.textContent = t("logo_search_no_results");
          return;
        }

        results.forEach((item) => {
          const card = document.createElement("div");
          card.className = "logo-card";
          card.setAttribute("role", "button");
          card.setAttribute("tabindex", "0");

          let badgeClass = "badge-tv-logo";
          if (item.sourceName.startsWith("iptv-org")) badgeClass = "badge-iptv-org";
          else if (item.sourceName.includes("Wikimedia"))
            badgeClass = "badge-wikimedia";

          card.innerHTML = `
            <div class="logo-card-img-wrap"></div>
            <div class="logo-card-title" title="${escapeHtml(item.title)}">${escapeHtml(item.title)}</div>
            <div class="logo-card-meta">
              <span class="logo-source-badge ${badgeClass}">${escapeHtml(item.sourceName)}</span>
              <span class="logo-format-badge">${escapeHtml(item.format)}</span>
            </div>
          `;

          const imgWrap = card.querySelector(".logo-card-img-wrap");
          appendSafeImage(imgWrap, item.thumbUrl || item.url, {
            onErrorMode: "errSpan",
            lazy: true,
          });

          card.onclick = () => {
            closeModal(item.url);
          };
          card.onkeydown = (e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              closeModal(item.url);
            }
          };

          gridEl.appendChild(card);
        });
      } catch (err) {
        if (seq !== logoSearchSeq) return;
        statusEl.classList.remove("u-hidden");
        statusEl.textContent = t("logo_search_error") + " " + formatBackendError(err);
        execBtn.disabled = false;
      }
    };

    const onBackdropClick = (e) => {
      if (e.target === modal) {
        e.stopPropagation();
        closeModal(null);
      }
    };
    modal.addEventListener("click", onBackdropClick);

    const closeModal = (url) => {
      modal.removeEventListener("click", onBackdropClick);
      modal.classList.add("u-hidden");
      modal.classList.remove("active");
      closeBtn.onclick = null;
      execBtn.onclick = null;
      input.onkeydown = null;
      resolve(url);
    };

    closeBtn.onclick = () => closeModal(null);
    execBtn.onclick = doSearch;
    input.onkeydown = (e) => {
      if (e.key === "Enter") doSearch();
    };

    doSearch();
  });
}

export function openChannelEditModal(channel) {
  return new Promise((resolve) => {
    const overlay = document.getElementById("channelEditModalOverlay");
    const origTitleEl = document.getElementById("channelEditOrigTitle");
    const nameInput = document.getElementById("channelEditNameInput");
    const logoInput = document.getElementById("channelEditLogoInput");
    const previewEl = document.getElementById("channelEditLogoPreview");
    const closeBtn = document.getElementById("channelEditCloseBtn");
    const cancelBtn = document.getElementById("channelEditCancelBtn");
    const saveBtn = document.getElementById("channelEditSaveBtn");
    const resetBtn = document.getElementById("channelEditResetBtn");
    const searchBtn = document.getElementById("channelEditLogoSearchBtn");

    const origName = channel.originalName || channel.name;
    origTitleEl.textContent = `${t("original_channel_name")}: ${origName} (ID: ${channel.id})`;

    nameInput.value = channel.customName || "";
    logoInput.value = channel.customIcon || "";

    let previewSeq = 0;
    const updatePreview = () => {
      const seq = ++previewSeq;
      const url = logoInput.value.trim();
      const currentEffectiveRaw = (channel.customIcon || channel.icon || "").trim();
      const useCached =
        channel.cachedIcon &&
        ((!url && !channel.customIcon) || (url && url === currentEffectiveRaw));
      const displayUrl = useCached
        ? channel.cachedIcon
        : url || channel.cachedIcon || channel.icon || "";
      previewEl.innerHTML = "";
      if (displayUrl) {
        const img = appendSafeImage(previewEl, displayUrl, {
          onErrorMode: "errSpan",
        });
        if (
          img &&
          !displayUrl.startsWith("http://epgimg.localhost/") &&
          (displayUrl.startsWith("http://") || displayUrl.startsWith("https://"))
        ) {
          img.onerror = () => {
            img.onerror = null;
            invoke("cache_logo", { url: displayUrl })
              .then((dataUri) => {
                if (seq !== previewSeq || !previewEl.isConnected) return;
                if (dataUri) {
                  previewEl.innerHTML = "";
                  appendSafeImage(previewEl, dataUri, { onErrorMode: "errSpan" });
                } else {
                  const span = document.createElement("span");
                  span.className = "img-error-fallback";
                  span.textContent = "ERR";
                  previewEl.replaceChildren(span);
                }
              })
              .catch(() => {
                if (seq !== previewSeq || !previewEl.isConnected) return;
                const span = document.createElement("span");
                span.className = "img-error-fallback";
                span.textContent = "ERR";
                previewEl.replaceChildren(span);
              });
          };
        }
      } else {
        const tvSvg = Icons.get("device-tv", { size: 24 }) || "TV";
        previewEl.innerHTML = `<span class="logo-preview-placeholder">${tvSvg}</span>`;
      }
    };

    updatePreview();
    logoInput.oninput = updatePreview;

    if (searchBtn) {
      searchBtn.onclick = async (e) => {
        if (e) e.stopPropagation();
        const queryName =
          nameInput.value.trim() ||
          channel.customName ||
          channel.originalName ||
          channel.name;
        const actualSourceId = channel.sourceId || state.currentSourceId;
        const srcObj = state.sources.find((s) => s.id === actualSourceId);
        const country =
          channel.countryCode || (srcObj ? srcObj.countryCode : null) || "HU";
        const selectedUrl = await openLogoSearchModal(queryName, country);
        if (selectedUrl) {
          logoInput.value = selectedUrl;
          updatePreview();
        }
      };
    }

    const cleanup = (result) => {
      overlay.classList.remove("active");
      closeBtn.onclick = null;
      cancelBtn.onclick = null;
      saveBtn.onclick = null;
      resetBtn.onclick = null;
      if (searchBtn) searchBtn.onclick = null;
      logoInput.oninput = null;
      resolve(result);
    };

    closeBtn.onclick = () => cleanup(null);
    cancelBtn.onclick = () => cleanup(null);

    saveBtn.onclick = () => {
      cleanup({
        action: "save",
        name: nameInput.value.trim(),
        logo: logoInput.value.trim(),
      });
    };

    resetBtn.onclick = () => {
      cleanup({
        action: "reset",
        name: "",
      });
    };

    overlay.classList.add("active");
    setTimeout(() => {
      nameInput.focus();
      nameInput.select();
    }, 60);
  });
}

export function updateGridCornerButton() {
  const btn = document.getElementById("gridHomeBtn");
  if (!btn) return;

  const iconEl = btn.querySelector(".grid-home-icon");
  const labelEl = btn.querySelector(".grid-home-label");

  if (state.activeSingleChannelId) {
    btn.classList.add("back-mode");
    btn.title = t("grid_back_btn_title");
    if (iconEl) {
      iconEl.setAttribute("data-icon", "arrow-left");
      iconEl.innerHTML = iconHtml("arrow-left", 18);
    }
    if (labelEl) {
      if (state.currentLayout === "horizontal") {
        labelEl.textContent = t("grid_back_btn_label");
        labelEl.classList.remove("u-hidden");
      } else {
        labelEl.textContent = "";
        labelEl.classList.add("u-hidden");
      }
    }
  } else {
    btn.classList.remove("back-mode");
    btn.title = t("grid_home_btn_title");
    if (iconEl) {
      iconEl.setAttribute("data-icon", "home");
      iconEl.innerHTML = iconHtml("home", 18);
    }
    if (labelEl) {
      if (state.currentLayout === "horizontal") {
        labelEl.textContent = t("grid_home_btn_label");
        labelEl.classList.remove("u-hidden");
      } else {
        labelEl.textContent = "";
        labelEl.classList.add("u-hidden");
      }
    }
  }
}

export function formatDayHeader(dateStr) {
  const date = new Date(dateStr + "T00:00:00");
  const months = t("months");
  const days = t("days");
  const y = date.getFullYear();
  const m = months[date.getMonth()];
  const d = date.getDate();
  const dayName = days[date.getDay()];

  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const target = new Date(date);
  target.setHours(0, 0, 0, 0);
  const isToday = Math.round((target - today) / (1000 * 60 * 60 * 24)) === 0;

  const fullDateStr =
    getCurrentLang() === "english" ? `${m} ${d}, ${y}` : `${y}. ${m} ${d}.`;

  let dayLabel = dayName;
  if (isToday) {
    dayLabel = `${dayName} (${t("day_today")})`;
  }

  return { fullDateStr, dayLabel, isToday };
}

export function updateAllFavBtnState() {
  const isAllFav = state.currentSourceId === "__ALL_FAVORITES__";
  const btn = document.getElementById("allFavChannelsBtn");
  if (btn) {
    const iconEl = document.getElementById("allFavChannelsIcon");
    if (isAllFav) {
      btn.classList.add("active");
      if (iconEl) {
        iconEl.setAttribute("data-icon", "star-filled");
        iconEl.innerHTML = iconHtml("star-filled", 15);
      }
    } else {
      btn.classList.remove("active");
      if (iconEl) {
        iconEl.setAttribute("data-icon", "star");
        iconEl.innerHTML = iconHtml("star", 15);
      }
    }
  }
  const mobileBtn = document.getElementById("mobileAllFavBtn");
  if (mobileBtn) {
    mobileBtn.classList.toggle("active", isAllFav);
    const mobileIcon = document.getElementById("mobileAllFavIcon");
    if (mobileIcon) {
      mobileIcon.innerHTML = iconHtml(isAllFav ? "star-filled" : "star", 16);
    }
  }
}

export function updateLayoutButtonUi() {
  const btn = document.getElementById("layoutToggleBtn");
  const icon = document.getElementById("layoutToggleIcon");
  const label = document.getElementById("layoutToggleLabel");
  if (!btn) return;

  if (state.currentLayout === "horizontal") {
    btn.classList.add("horizontal-active");
    if (icon) {
      icon.setAttribute("data-icon", "layout-columns");
      icon.innerHTML = iconHtml("layout-columns", 16);
    }
    if (label) {
      label.textContent = t("btn_layout_vertical");
    }
    btn.title = t("title_layout_toggle_vert");
  } else {
    btn.classList.remove("horizontal-active");
    if (icon) {
      icon.setAttribute("data-icon", "layout-rows");
      icon.innerHTML = iconHtml("layout-rows", 16);
    }
    if (label) {
      label.textContent = t("btn_layout_horizontal");
    }
    btn.title = t("title_layout_toggle");
  }
  updateGridCornerButton();
}

export function renderEmptySourcesState() {
  const activeBadge = document.getElementById("activeChannelBadge");
  if (activeBadge) activeBadge.classList.add("u-hidden");
  const html = `
                <div class="empty-grid-notice">
                    <h2>${t("empty_sources_title")}</h2>
                    <p>${t("empty_sources_desc", { btn: t("settings_btn") })}</p>
                    <button id="emptySourcesOpenSettingsBtn" class="btn btn-green">${t("empty_sources_btn")}</button>
                </div>
            `;
  const openEmptySourcesAddFlow = () => {
    document.getElementById("settingsBtn")?.click();
    const toggleBtn = document.getElementById("toggleAddSourceBtn");
    if (toggleBtn && toggleBtn.getAttribute("aria-expanded") !== "true") {
      toggleBtn.click();
    }
  };
  const mobileStage = document.getElementById("mobileEpgStage");
  if (document.body.classList.contains("platform-android") && mobileStage) {
    mobileStage.innerHTML = html;
    const openBtn = mobileStage.querySelector("#emptySourcesOpenSettingsBtn");
    if (openBtn) {
      openBtn.onclick = openEmptySourcesAddFlow;
    }
    const mobileDateSel = document.getElementById("mobileDateSelect");
    if (mobileDateSel) mobileDateSel.innerHTML = "";
    document.getElementById("mobileDateRow")?.classList.add("u-hidden");
    document.getElementById("mobileEpgBottomBar")?.classList.add("u-hidden");
    document.getElementById("mobileChannelBar")?.classList.add("u-hidden");
  } else {
    const container = document.getElementById("channelsContainer");
    container.innerHTML = html;
    const openBtn = document.getElementById("emptySourcesOpenSettingsBtn");
    if (openBtn) {
      openBtn.onclick = openEmptySourcesAddFlow;
    }
  }
  document.getElementById("timeColumn").innerHTML = "";
  document.getElementById("dateSelect").innerHTML = "";
}

export function renderEmptyFavoritesState() {
  const activeBadge = document.getElementById("activeChannelBadge");
  if (activeBadge) activeBadge.classList.add("u-hidden");
  const html = `
                <div class="empty-grid-notice">
                    <h2>${t("no_favorite_channels_title")}</h2>
                    <p>${t("no_favorite_channels_desc")}</p>
                </div>
            `;
  const mobileStage = document.getElementById("mobileEpgStage");
  if (document.body.classList.contains("platform-android") && mobileStage) {
    mobileStage.innerHTML = html;
    const mobileDateSel = document.getElementById("mobileDateSelect");
    if (mobileDateSel) mobileDateSel.innerHTML = "";
    document.getElementById("mobileDateRow")?.classList.add("u-hidden");
    document.getElementById("mobileEpgBottomBar")?.classList.add("u-hidden");
    document.getElementById("mobileChannelBar")?.classList.add("u-hidden");
  } else {
    document.getElementById("channelsContainer").innerHTML = html;
  }
  document.getElementById("timeColumn").innerHTML = "";
  document.getElementById("dateSelect").innerHTML = "";
}

export function escapeHtml(text) {
  if (text === null || text === undefined) return "";
  return String(text)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#039;");
}

export function isSafeImageSrc(url) {
  if (!url || typeof url !== "string") return false;
  const trimmed = url.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (
    lower.startsWith("http://") ||
    lower.startsWith("https://") ||
    lower.startsWith("epgimg://") ||
    lower.startsWith("data:image/") ||
    lower.startsWith("blob:")
  ) {
    return true;
  }
  // Allow relative paths without a URI scheme
  return !/^[a-z][a-z0-9+.-]*:/i.test(trimmed);
}

export function formatBackendError(err) {
  const raw = String(err || "").trim();
  if (!raw) return t("status_error");
  if (raw.includes("ERR_TMDB_KEY_MISSING")) return t("tmdb_err_key_missing");
  if (raw.includes("ERR_TMDB_INVALID_KEY")) return t("tmdb_err_invalid_key");
  if (raw.includes("ERR_INVALID_URL")) return t("err_invalid_url");
  if (raw.includes("ERR_SAF_FILE_TOO_LARGE")) return t("err_file_too_large");
  return raw;
}

export async function runUiAction(fn, options = {}) {
  try {
    return await fn();
  } catch (err) {
    console.error("[UI Action error]:", err);
    if (typeof options.onError === "function") {
      try {
        await options.onError(err);
      } catch (_) {}
    } else if (!options.silent) {
      await showAlert(
        t("alert_error_title"),
        formatBackendError(err),
      ).catch(() => {});
    }
    return null;
  }
}

export function appendSafeImage(container, src, options = {}) {
  if (!container || !isSafeImageSrc(src)) return null;
  const trimmed = src.trim();
  const img = document.createElement("img");
  if (options.className) img.className = options.className;
  img.alt = "";
  img.decoding = "async";
  if (options.lazy) img.loading = "lazy";
  if (/^https?:\/\//i.test(trimmed)) {
    img.referrerPolicy = "no-referrer";
  }
  img.src = trimmed;
  img.onerror = () => {
    img.onerror = null;
    if (options.onErrorMode === "errSpan") {
      const span = document.createElement("span");
      span.className = "img-error-fallback";
      span.textContent = "ERR";
      container.replaceChildren(span);
    } else if (options.onErrorMode === "errText") {
      container.textContent = "ERR";
    } else {
      img.classList.add("u-hidden");
    }
  };
  if (options.prepend) {
    container.prepend(img);
  } else {
    container.appendChild(img);
  }
  return img;
}

export function formatByteSize(bytes) {
  if (!bytes || bytes <= 0) return "0 B";
  if (bytes < 1024) return bytes + " B";
  if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + " KB";
  return (bytes / (1024 * 1024)).toFixed(2) + " MB";
}

export function setExportImportStatus(elementId, text, type = "loading") {
  const el = document.getElementById(elementId);
  if (!el) return;
  el.className = `export-import-status status-${type}`;
  el.textContent = text;
  el.classList.remove("u-hidden");
  if (type !== "loading") {
    setTimeout(() => {
      if (el.textContent === text) {
        el.classList.add("u-hidden");
      }
    }, 6000);
  }
}

export function attachLiveSearchInput({
  input,
  clearBtn,
  onFilter,
  debounceMs = 300,
}) {
  if (!input) return null;
  let debounceTimer = null;

  const syncClearBtn = () => {
    if (clearBtn) {
      clearBtn.classList.toggle("u-hidden", !input.value);
    }
  };

  const triggerImmediate = () => {
    clearTimeout(debounceTimer);
    syncClearBtn();
    if (typeof onFilter === "function") {
      onFilter(input.value);
    }
  };

  const clearAndTrigger = () => {
    clearTimeout(debounceTimer);
    input.value = "";
    syncClearBtn();
    if (typeof input.focus === "function") {
      input.focus();
    }
    if (typeof onFilter === "function") {
      onFilter("");
    }
  };

  input.oninput = () => {
    syncClearBtn();
    clearTimeout(debounceTimer);
    debounceTimer = setTimeout(() => {
      if (typeof onFilter === "function") {
        onFilter(input.value);
      }
    }, debounceMs);
  };

  input.onkeydown = (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      triggerImmediate();
    } else if (e.key === "Escape" && input.value) {
      e.preventDefault();
      if (typeof e.stopPropagation === "function") {
        e.stopPropagation();
      }
      clearAndTrigger();
    }
  };

  if (clearBtn) {
    clearBtn.onclick = (e) => {
      if (e && typeof e.stopPropagation === "function") {
        e.stopPropagation();
      }
      clearAndTrigger();
    };
  }

  syncClearBtn();

  return {
    input,
    clearBtn,
    syncClearBtn,
    getValue: () => input.value,
    setValue: (val) => {
      input.value = val || "";
      syncClearBtn();
    },
    clear: () => {
      clearTimeout(debounceTimer);
      input.value = "";
      syncClearBtn();
    },
    destroy: () => {
      clearTimeout(debounceTimer);
    },
  };
}

export function createLiveSearchBox({
  inputId,
  clearBtnId,
  placeholderKey = "search_placeholder",
  initialValue = "",
  debounceMs = 300,
  onFilter,
}) {
  const wrap = document.createElement("div");
  wrap.className = "search-box";

  const inputWrap = document.createElement("div");
  inputWrap.className = "search-input-wrap";

  const input = document.createElement("input");
  input.type = "text";
  if (inputId) input.id = inputId;
  input.placeholder = t(placeholderKey);
  input.setAttribute("data-i18n-placeholder", placeholderKey);
  input.autocomplete = "off";
  input.value = initialValue || "";

  const clearBtn = document.createElement("button");
  clearBtn.type = "button";
  clearBtn.className = "search-input-clear-btn u-hidden";
  if (clearBtnId) clearBtn.id = clearBtnId;
  clearBtn.title = t("clear_search");
  clearBtn.setAttribute("data-i18n-title", "clear_search");
  clearBtn.innerHTML = iconHtml("x", 14);

  inputWrap.appendChild(input);
  inputWrap.appendChild(clearBtn);
  wrap.appendChild(inputWrap);

  const ctrl = attachLiveSearchInput({
    input,
    clearBtn,
    onFilter,
    debounceMs,
  });

  return {
    element: wrap,
    input,
    clearBtn,
    getValue: ctrl.getValue,
    setValue: ctrl.setValue,
    clear: ctrl.clear,
    syncClearBtn: ctrl.syncClearBtn,
    refreshLabels: () => {
      input.placeholder = t(placeholderKey);
      clearBtn.title = t("clear_search");
    },
    destroy: ctrl.destroy,
  };
}
