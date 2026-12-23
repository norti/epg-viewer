import assert from "node:assert";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, "..", "..", "..");

const huDict = JSON.parse(
  fs.readFileSync(path.join(repoRoot, "public", "languages", "hungarian.lng"), "utf8"),
);
const enDict = JSON.parse(
  fs.readFileSync(path.join(repoRoot, "public", "languages", "english.lng"), "utf8"),
);

// Minimal DOM harness for testing sources.js interactions in Node.js
function makeEl(tagName = "div", id = "") {
  const classes = new Set();
  const attrs = new Map();
  const children = [];
  const listeners = new Map();

  const el = {
    tagName: tagName.toUpperCase(),
    id,
    dataset: {},
    value: "",
    textContent: "",
    title: "",
    disabled: false,
    hidden: false,
    noValidate: false,
    onclick: null,
    onchange: null,
    onsubmit: null,
    parentElement: null,
    children,
    childNodes: children,
    options: [],
    _innerHTML: "",
    get innerHTML() {
      return this._innerHTML;
    },
    set innerHTML(val) {
      this._innerHTML = String(val ?? "");
      if (this._innerHTML === "") {
        children.length = 0;
        this.options.length = 0;
      }
    },
    get className() {
      return Array.from(classes).join(" ");
    },
    set className(val) {
      classes.clear();
      String(val || "")
        .split(/\s+/)
        .filter(Boolean)
        .forEach((c) => classes.add(c));
    },
    classList: {
      add: (...cls) => cls.forEach((c) => classes.add(c)),
      remove: (...cls) => cls.forEach((c) => classes.delete(c)),
      toggle: (c, force) => {
        if (force === undefined) {
          if (classes.has(c)) {
            classes.delete(c);
            return false;
          }
          classes.add(c);
          return true;
        }
        if (force) classes.add(c);
        else classes.delete(c);
        return Boolean(force);
      },
      contains: (c) => classes.has(c),
    },
    setAttribute(k, v) {
      attrs.set(k, String(v));
    },
    getAttribute(k) {
      return attrs.has(k) ? attrs.get(k) : null;
    },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    removeEventListener() {},
    appendChild(child) {
      child.parentElement = el;
      children.push(child);
      if (el.tagName === "SELECT" && child.tagName === "OPTION") {
        el.options.push(child);
        if (child.selected) el.value = child.value;
      }
      return child;
    },
    remove() {
      if (el.parentElement) {
        const idx = el.parentElement.children.indexOf(el);
        if (idx >= 0) el.parentElement.children.splice(idx, 1);
        el.parentElement = null;
      }
    },
    focus() {
      el._focused = true;
    },
    scrollIntoView() {
      el._scrolledIntoView = true;
    },
    querySelector(sel) {
      return el.querySelectorAll(sel)[0] || null;
    },
    querySelectorAll(sel) {
      const parts = sel.split(",").map((s) => s.trim()).filter(Boolean);
      const matchesOne = (node, p) => {
        const attrMatch = p.match(/^\.([a-zA-Z0-9_-]+)\[data-source-id="(.+)"\]$/);
        if (attrMatch) {
          return node.classList?.contains(attrMatch[1]) && node.dataset?.sourceId === attrMatch[2];
        }
        const multiClass = p.match(/^\.([a-zA-Z0-9_-]+)\.([a-zA-Z0-9_-]+)$/);
        if (multiClass) {
          return node.classList?.contains(multiClass[1]) && node.classList?.contains(multiClass[2]);
        }
        if (p.startsWith(".")) {
          return node.classList?.contains(p.slice(1));
        }
        return false;
      };
      const out = [];
      const walk = (node) => {
        for (const c of node.children || []) {
          if (parts.some((p) => matchesOne(c, p))) out.push(c);
          walk(c);
        }
      };
      walk(el);
      return out;
    },
  };
  return el;
}

const byId = new Map();
const rootDoc = makeEl("document");

function registerId(el) {
  if (el.id) byId.set(el.id, el);
  return el;
}

const toggleBtn = registerId(makeEl("button", "toggleAddSourceBtn"));
const toggleIcon = makeEl("span");
toggleIcon.className = "toggle-add-source-icon";
toggleBtn.appendChild(toggleIcon);
rootDoc.appendChild(toggleBtn);

const addPanel = registerId(makeEl("form", "sourceAddPanel"));
addPanel.className = "source-input-box u-hidden";
addPanel.hidden = true;
rootDoc.appendChild(addPanel);

const sortAzBtn = registerId(makeEl("button", "sortSourcesAzBtn"));
const updateAllBtn = registerId(makeEl("button", "updateAllSourcesBtn"));
const clearDbBtn = registerId(makeEl("button", "clearDbBtn"));
const saveSourceBtn = registerId(makeEl("button", "saveSourceBtn"));
const statusEl = registerId(makeEl("span", "status"));
const sourceSelect = registerId(makeEl("select", "sourceSelect"));
const sourcesList = registerId(makeEl("div", "sourcesList"));
const sourceNameInput = registerId(makeEl("input", "sourceNameInput"));
const sourceUrlInput = registerId(makeEl("input", "sourceUrlInput"));
const sourceCountrySelect = registerId(makeEl("select", "sourceCountrySelect"));
const sourceOffsetInput = registerId(makeEl("input", "sourceOffsetInput"));
const channelsContainer = registerId(makeEl("div", "channelsContainer"));
const timeColumn = registerId(makeEl("div", "timeColumn"));
const dateSelect = registerId(makeEl("select", "dateSelect"));

for (const el of [
  sortAzBtn,
  updateAllBtn,
  clearDbBtn,
  saveSourceBtn,
  statusEl,
  sourceSelect,
  sourcesList,
  sourceNameInput,
  sourceUrlInput,
  sourceCountrySelect,
  sourceOffsetInput,
  channelsContainer,
  timeColumn,
  dateSelect,
]) {
  rootDoc.appendChild(el);
}

// Enhance sourcesList row innerHTML parsing so row sub-elements can be queried
function hydrateSourceItemDom(item) {
  const html = item._innerHTML;
  const updBtn = makeEl("button");
  updBtn.className = "btn btn-green btn-source-update";
  const editBtn = makeEl("button");
  editBtn.className = "btn btn-blue btn-source-edit";
  const delBtn = makeEl("button");
  delBtn.className = "btn btn-red btn-source-delete";
  const upBtn = makeEl("button");
  upBtn.className = "btn-order-arrow btn-up";
  const downBtn = makeEl("button");
  downBtn.className = "btn-order-arrow btn-down";
  const dragHandle = makeEl("span");
  dragHandle.className = "source-drag-handle";
  const toggleUrlBtn = makeEl("button");
  toggleUrlBtn.className = "btn-icon-only btn-toggle-source-url";
  const urlRow = makeEl("div");
  urlRow.className = "source-url-row u-hidden";
  const urlEl = makeEl("div");
  urlEl.className = "source-url";
  const statAll = makeEl("span");
  statAll.className = "source-stat-badge source-stat-all";
  const statFav = makeEl("span");
  statFav.className = "source-stat-badge source-stat-fav";
  const statHid = makeEl("span");
  statHid.className = "source-stat-badge source-stat-hid";
  const infoEl = makeEl("span");
  infoEl.className = "source-update-info";
  const infoMatch = html.match(/<span class="source-update-info">([\s\S]*?)<\/span>\s*<button/);
  if (infoMatch) infoEl.innerHTML = infoMatch[1];

  const offsetMatch = html.match(/<span class="source-offset-badge">([\s\S]*?)<\/span>/);
  const offsetEl = makeEl("span");
  offsetEl.className = "source-offset-badge";
  if (offsetMatch) offsetEl.textContent = offsetMatch[1];

  item.children.length = 0;
  for (const c of [
    updBtn,
    editBtn,
    delBtn,
    upBtn,
    downBtn,
    dragHandle,
    toggleUrlBtn,
    urlRow,
    urlEl,
    statAll,
    statFav,
    statHid,
    infoEl,
    offsetEl,
  ]) {
    item.appendChild(c);
  }
}

function hydrateInlineFormDom(form) {
  const nameIn = makeEl("input");
  nameIn.className = "source-edit-name";
  const urlIn = makeEl("input");
  urlIn.className = "source-edit-url";
  const countrySel = makeEl("select");
  countrySel.className = "source-edit-country";
  const offsetIn = makeEl("input");
  offsetIn.className = "source-edit-offset";
  const saveBtn = makeEl("button");
  saveBtn.className = "btn btn-green btn-source-inline-save";
  const cancelBtn = makeEl("button");
  cancelBtn.className = "btn btn-red btn-icon-only btn-source-inline-cancel";
  form.children.length = 0;
  for (const c of [nameIn, urlIn, countrySel, offsetIn, saveBtn, cancelBtn]) {
    form.appendChild(c);
  }
}

globalThis.CSS = { escape: (s) => String(s) };
globalThis.requestAnimationFrame = (fn) => fn();
globalThis.window = {};
globalThis.document = {
  body: makeEl("body"),
  getElementById: (id) => byId.get(id) || null,
  querySelector: (sel) => rootDoc.querySelector(sel),
  querySelectorAll: (sel) => rootDoc.querySelectorAll(sel),
  createElement: (tag) => {
    const el = makeEl(tag);
    const origDesc = Object.getOwnPropertyDescriptor(el, "innerHTML");
    Object.defineProperty(el, "innerHTML", {
      get: origDesc.get,
      set(val) {
        origDesc.set.call(this, val);
        if (this.classList.contains("source-item") && String(val).includes("source-row-header")) {
          hydrateSourceItemDom(this);
        } else if (this.classList.contains("source-inline-edit-form") && String(val).includes("source-edit-name")) {
          hydrateInlineFormDom(this);
        }
      },
    });
    return el;
  },
  addEventListener: () => {},
  removeEventListener: () => {},
};

const { state, setInvokeForTesting } = await import("../application/state.js");
const { setLanguageForTesting } = await import("../application/i18n.js");
const {
  formatSourceOffsetBadge,
  setAddSourcePanelOpen,
  loadSourcesDropdown,
  editSource,
  updateAllSources,
  handleEpgImportProgress,
  initSources,
} = await import("../application/sources.js");

// 1. HTML structure check: no heading in #tabPaneSources, +/- button before A-Z, add panel hidden
{
  const html = fs.readFileSync(path.join(repoRoot, "public", "index.html"), "utf8");
  const paneStart = html.indexOf('id="tabPaneSources"');
  const paneEnd = html.indexOf('id="tabPaneChannels"');
  const paneHtml = html.slice(paneStart, paneEnd);
  assert.ok(
    !paneHtml.includes('data-i18n="sources_heading"'),
    "tabPaneSources must not render the sources_heading text",
  );
  const idxToggle = paneHtml.indexOf('id="toggleAddSourceBtn"');
  const idxAz = paneHtml.indexOf('id="sortSourcesAzBtn"');
  const idxUpdateAll = paneHtml.indexOf('id="updateAllSourcesBtn"');
  assert.ok(idxToggle > -1 && idxAz > idxToggle && idxUpdateAll > idxAz, "Button order must be +/-, A-Z, Update All");
  assert.ok(paneHtml.includes('id="sourceAddPanel"') && paneHtml.includes("u-hidden"), "sourceAddPanel must start hidden");
}

// 2. Localized offset badge test (HU & EN)
{
  setLanguageForTesting("hungarian", huDict, enDict);
  assert.strictEqual(formatSourceOffsetBadge(0), "(Eltérés: +0 óra)");
  assert.strictEqual(formatSourceOffsetBadge(2), "(Eltérés: +2 óra)");
  assert.strictEqual(formatSourceOffsetBadge(-3), "(Eltérés: -3 óra)");

  setLanguageForTesting("english", enDict, enDict);
  assert.strictEqual(formatSourceOffsetBadge(0), "(Offset: +0h)");
  assert.strictEqual(formatSourceOffsetBadge(2), "(Offset: +2h)");
  assert.strictEqual(formatSourceOffsetBadge(-3), "(Offset: -3h)");
}

// 3. +/- Toggle button state transitions
{
  setLanguageForTesting("hungarian", huDict, enDict);
  initSources();
  assert.strictEqual(addPanel.classList.contains("u-hidden"), true);
  assert.strictEqual(addPanel.hidden, true);
  assert.strictEqual(toggleBtn.getAttribute("aria-expanded"), "false");
  assert.strictEqual(toggleIcon.getAttribute("data-icon"), "plus");

  toggleBtn.onclick();
  assert.strictEqual(addPanel.classList.contains("u-hidden"), false);
  assert.strictEqual(addPanel.hidden, false);
  assert.strictEqual(toggleBtn.getAttribute("aria-expanded"), "true");
  assert.strictEqual(toggleIcon.getAttribute("data-icon"), "minus");

  toggleBtn.onclick();
  assert.strictEqual(addPanel.classList.contains("u-hidden"), true);
  assert.strictEqual(addPanel.hidden, true);
  assert.strictEqual(toggleBtn.getAttribute("aria-expanded"), "false");
  assert.strictEqual(toggleIcon.getAttribute("data-icon"), "plus");

  // Direct API check
  setAddSourcePanelOpen(true, { focus: true });
  assert.strictEqual(sourceNameInput._focused, true);
  setAddSourcePanelOpen(false);
}

// 4. In-place edit on existing source
{
  setLanguageForTesting("hungarian", huDict, enDict);
  const savedPayloads = [];
  state.sources = [
    {
      id: "src_1",
      name: "musortv.hu",
      url: "https://example.com/epg1.xml.gz",
      countryCode: "HU",
      timeOffset: 0,
      lastDownloaded: "2026-12-23T10:00:00.000Z",
      channelCount: 171,
      favoriteCount: 31,
      hiddenCount: 106,
    },
  ];
  state.currentSourceId = "src_other";
  setInvokeForTesting(async (cmd, args) => {
    if (cmd === "save_source") {
      savedPayloads.push(args.source);
      state.sources = state.sources.map((s) =>
        s.id === args.source.id ? { ...s, ...args.source, lastDownloaded: s.lastDownloaded } : s,
      );
      return;
    }
    if (cmd === "get_sources") return state.sources;
    return [];
  });

  loadSourcesDropdown();
  const row = sourcesList.querySelector('.source-item[data-source-id="src_1"]');
  assert.ok(row, "source row rendered");
  assert.strictEqual(row.querySelector(".source-offset-badge").textContent, "(Eltérés: +0 óra)");
  assert.strictEqual(row.querySelector(".source-inline-edit-form"), null);

  editSource("src_1");
  const form = row.querySelector(".source-inline-edit-form");
  assert.ok(form, "inline edit form opened inside source item");
  assert.strictEqual(row.classList.contains("is-editing"), true);
  assert.strictEqual(form.querySelector(".source-edit-name").value, "musortv.hu");
  assert.strictEqual(form.querySelector(".source-edit-url").value, "https://example.com/epg1.xml.gz");

  form.querySelector(".source-edit-name").value = "musortv.hu edited";
  form.querySelector(".source-edit-offset").value = "2";
  await form.onsubmit({ preventDefault() {} });

  assert.strictEqual(savedPayloads.length, 1);
  assert.strictEqual(savedPayloads[0].id, "src_1");
  assert.strictEqual(savedPayloads[0].name, "musortv.hu edited");
  assert.strictEqual(savedPayloads[0].timeOffset, 2);

  const rerenderedRow = sourcesList.querySelector('.source-item[data-source-id="src_1"]');
  assert.strictEqual(rerenderedRow.querySelector(".source-inline-edit-form"), null, "inline form closed after save");
  assert.strictEqual(rerenderedRow.querySelector(".source-offset-badge").textContent, "(Eltérés: +2 óra)");
}

// 5. Refresh All per-source live status & sequential timestamp updates
{
  setLanguageForTesting("hungarian", huDict, enDict);
  const dbSources = [
    {
      id: "src_a",
      name: "Source A",
      url: "https://example.com/a.xml",
      countryCode: "HU",
      timeOffset: 0,
      lastDownloaded: "2026-12-20T08:00:00.000Z",
      channelCount: 10,
      favoriteCount: 2,
      hiddenCount: 0,
    },
    {
      id: "src_b",
      name: "Source B",
      url: "https://example.com/b.xml",
      countryCode: "AT",
      timeOffset: 1,
      lastDownloaded: "2026-12-20T08:05:00.000Z",
      channelCount: 20,
      favoriteCount: 3,
      hiddenCount: 1,
    },
  ];
  state.sources = dbSources.map((s) => ({ ...s }));
  state.currentSourceId = "";

  const observedSnapshots = [];

  setInvokeForTesting(async (cmd, args) => {
    if (cmd === "update_source_epg") {
      const rowA = sourcesList.querySelector('.source-item[data-source-id="src_a"]');
      const rowB = sourcesList.querySelector('.source-item[data-source-id="src_b"]');

      if (args.sourceId === "src_a") {
        // Both rows must be disabled; rowA shows updating status
        assert.strictEqual(updateAllBtn.disabled, true);
        assert.strictEqual(rowA.querySelector(".btn-source-update").disabled, true);
        assert.strictEqual(rowB.querySelector(".btn-source-update").disabled, true);
        assert.ok(
          rowA.querySelector(".source-update-info").innerHTML.includes(huDict.status_updating),
          "Row A must display updating status when starting",
        );

        // Emit live Rust-format progress event (phase, bytesDownloaded, programmesParsed)
        handleEpgImportProgress({
          sourceId: "src_a",
          phase: "downloading",
          bytesDownloaded: 2 * 1048576,
          bytesTotal: 4 * 1048576,
          programmesParsed: 0,
        });
        assert.ok(
          rowA.querySelector(".source-update-info").innerHTML.includes("2.0 MB"),
          "Row A must reflect live download progress",
        );
        assert.ok(statusEl.textContent.includes("2.0 MB"), "Status bar must reflect live download progress");

        handleEpgImportProgress({
          sourceId: "src_a",
          phase: "saving",
          bytesDownloaded: 4 * 1048576,
          bytesTotal: 4 * 1048576,
          programmesParsed: 1234,
        });
        assert.ok(
          rowA.querySelector(".source-update-info").innerHTML.includes("1234"),
          "Row A must reflect live saving progress",
        );

        // Simulate DB update for src_a
        dbSources[0] = {
          ...dbSources[0],
          lastDownloaded: "2026-12-23T12:00:00.000Z",
          channelCount: 15,
        };
      } else if (args.sourceId === "src_b") {
        // BEFORE src_b finishes, rowA MUST ALREADY show its updated count & non-updating timestamp,
        // while still staying disabled because Refresh All is still running!
        observedSnapshots.push({
          rowAInfo: rowA.querySelector(".source-update-info").innerHTML,
          rowAAll: rowA.querySelector(".source-stat-all").textContent,
          rowABtnText: rowA.querySelector(".btn-source-update").textContent,
          rowABtnDisabled: rowA.querySelector(".btn-source-update").disabled,
          rowBInfo: rowB.querySelector(".source-update-info").innerHTML,
        });

        dbSources[1] = {
          ...dbSources[1],
          lastDownloaded: "2026-12-23T12:01:00.000Z",
          channelCount: 25,
        };
      }
      return;
    }
    if (cmd === "get_sources") {
      return dbSources.map((s) => ({ ...s }));
    }
    return [];
  });

  loadSourcesDropdown();
  await updateAllSources();

  assert.strictEqual(observedSnapshots.length, 1);
  const snap = observedSnapshots[0];
  assert.ok(
    !snap.rowAInfo.includes("source-updating-status"),
    "Row A must already be updated to timestamp before Row B finishes",
  );
  assert.strictEqual(snap.rowAAll, `${huDict.source_stat_all}: 15`, "Row A stats must update right after Row A finishes");
  assert.strictEqual(snap.rowABtnText, huDict.btn_update, "Row A button label resets after Row A finishes");
  assert.strictEqual(snap.rowABtnDisabled, true, "Row A remains disabled while Refresh All is still running");
  assert.ok(
    snap.rowBInfo.includes(huDict.status_updating),
    "Row B must display updating status while Row B is running",
  );

  // After entire updateAllSources finishes, controls are re-enabled
  assert.strictEqual(state.isUpdatingAllSources, false);
  assert.strictEqual(updateAllBtn.disabled, false);
  assert.strictEqual(updateAllBtn.textContent, huDict.btn_update_all);
}

console.log("All Sources UI tests passed.");
