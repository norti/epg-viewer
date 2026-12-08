import assert from "node:assert";
import { state, setInvokeForTesting } from "../application/state.js";
import { setLanguageForTesting } from "../application/i18n.js";
import { renderEPG, invalidateEpgSourceCache } from "../application/epg.js";

function makeMockElement(tagName = "div", id = "") {
  const classes = new Set();
  const children = [];
  const attrs = new Map();
  const el = {
    tagName: tagName.toUpperCase(),
    id,
    style: {
      setProperty: () => {},
    },
    dataset: {},
    textContent: "",
    _innerHTML: "",
    get innerHTML() {
      return this._innerHTML;
    },
    set innerHTML(val) {
      this._innerHTML = String(val ?? "");
      if (this._innerHTML === "") {
        children.length = 0;
      }
    },
    src: "",
    value: "",
    title: "",
    scrollLeft: 0,
    scrollTop: 0,
    clientWidth: 1200,
    clientHeight: 800,
    offsetLeft: 0,
    offsetTop: 0,
    isConnected: true,
    children,
    childNodes: children,
    onclick: null,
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
        return !!force;
      },
      contains: (c) => classes.has(c),
    },
    setAttribute: (k, v) => attrs.set(k, v),
    getAttribute: (k) => attrs.get(k) ?? null,
    addEventListener: () => {},
    remove() {},
    appendChild(child) {
      if (child && child.isFragment) {
        for (const c of child.children) {
          children.push(c);
        }
        child.children.length = 0;
        return child;
      }
      children.push(child);
      return child;
    },
    querySelector(sel) {
      const cls = sel.startsWith(".") ? sel.slice(1) : null;
      const walk = (node) => {
        for (const c of node.children || []) {
          if (cls && c.classList?.contains(cls)) return c;
          const found = walk(c);
          if (found) return found;
        }
        return null;
      };
      return walk(el);
    },
    querySelectorAll() {
      return [];
    },
  };
  return el;
}

function setupEpgDom() {
  const elements = new Map();
  const getEl = (id) => {
    if (!elements.has(id)) elements.set(id, makeMockElement("div", id));
    return elements.get(id);
  };

  setLanguageForTesting("hungarian", {
    status_loading: "Betöltés...",
    grid_back_btn_title: "Vissza",
    grid_home_btn_title: "Kezdőlap",
    grid_back_btn: "Vissza",
    all_programs_badge: "Napi műsor",
    all_programs_badge_title: "Csatorna összes műsora több napra",
    day_today: "Ma",
    day_yesterday: "Tegnap",
    day_tomorrow: "Holnap",
    days: ["Vasárnap", "Hétfő", "Kedd", "Szerda", "Csütörtök", "Péntek", "Szombat"],
    months: [
      "jan.",
      "febr.",
      "márc.",
      "ápr.",
      "máj.",
      "jún.",
      "júl.",
      "aug.",
      "szept.",
      "okt.",
      "nov.",
      "dec.",
    ],
  });

  globalThis.window = {
    innerWidth: 1280,
    innerHeight: 800,
    matchMedia: () => ({ matches: false }),
  };
  globalThis.getComputedStyle = () => ({
    getPropertyValue: (prop) => {
      if (prop === "--channel-col-width") return "300";
      if (prop === "--channel-row-height") return "80";
      if (prop === "--header-height") return "80";
      return "";
    },
  });
  globalThis.requestAnimationFrame = (fn) => fn();

  const docEl = makeMockElement("html");
  globalThis.document = {
    documentElement: docEl,
    body: makeMockElement("body"),
    getElementById: getEl,
    querySelector: (sel) => {
      if (sel.startsWith("[data-date-str=")) {
        const match = sel.match(/\[data-date-str="([^"]+)"\]/);
        if (!match) return null;
        const container = getEl("channelsContainer");
        return (
          container.children.find((c) => c.dataset?.dateStr === match[1]) || null
        );
      }
      return null;
    },
    querySelectorAll: () => [],
    createElement: (tag) => makeMockElement(tag),
    createDocumentFragment: () => {
      const fragChildren = [];
      return {
        isFragment: true,
        children: fragChildren,
        childNodes: fragChildren,
        appendChild(child) {
          fragChildren.push(child);
          return child;
        },
      };
    },
  };

  state.currentSourceId = "src1";
  state.sources = [{ id: "src1", name: "HU", countryCode: "HU" }];
  state.selectedDateStr = "2026-12-08";
  state.currentStepMin = 30;
  state.currentMinuteHeight = 2;
  state.favorites = [];
  state.favoritesSet = new Set();
  state.epgData = {
    channels: [
      { id: "ch1", name: "M1", sourceId: "src1", isHidden: false },
      { id: "ch2", name: "RTL", sourceId: "src1", isHidden: false },
    ],
    rawChannels: [
      { id: "ch1", name: "M1", sourceId: "src1", isHidden: false },
      { id: "ch2", name: "RTL", sourceId: "src1", isHidden: false },
    ],
    programmes: [],
    dates: ["2026-12-08", "2026-12-09"],
    activeChannelIds: new Set(["ch1", "ch2"]),
    earliestActualStartTs: null,
    timeOffset: 0,
  };

  invalidateEpgSourceCache();
  setInvokeForTesting(async (cmd) => {
    if (cmd === "get_channel_programmes") {
      return [
        {
          channel: "ch1",
          sourceId: "src1",
          start: "20261208100000 +0100",
          stop: "20261208110000 +0100",
          title: "Reggeli Híradó",
          desc: "Hírek",
        },
        {
          channel: "ch1",
          sourceId: "src1",
          start: "20261209180000 +0100",
          stop: "20261209190000 +0100",
          title: "Esti Film",
          desc: "Akciófilm",
        },
      ];
    }
    if (cmd === "get_epg_window") {
      return [];
    }
    return null;
  });

  return { getEl };
}

async function flushAsync() {
  await new Promise((resolve) => setTimeout(resolve, 10));
}

async function testSingleChannelVerticalAndHorizontal() {
  const { getEl } = setupEpgDom();
  const epgGrid = getEl("epgGrid");
  const channelsContainer = getEl("channelsContainer");
  const viewport = getEl("epgViewport");

  // 1. Vertical single-channel multi-day view ("Napi műsor")
  state.currentLayout = "vertical";
  state.activeSingleChannelId = "ch1";
  renderEPG();
  await flushAsync();

  assert.strictEqual(epgGrid.classList.contains("is-single-channel"), true);
  assert.strictEqual(epgGrid.classList.contains("layout-horizontal"), false);
  assert.strictEqual(channelsContainer.children.length, 2);
  assert.strictEqual(
    channelsContainer.children[0].classList.contains("day-column-wrapper"),
    true,
  );
  assert.strictEqual(channelsContainer.children[0].dataset.dateStr, "2026-12-08");
  assert.strictEqual(channelsContainer.children[1].dataset.dateStr, "2026-12-09");
  assert.ok(channelsContainer.children[0].querySelector(".programme-grid"));

  // 2. Horizontal single-channel multi-day view ("Napi műsor")
  state.currentLayout = "horizontal";
  renderEPG();
  await flushAsync();

  assert.strictEqual(epgGrid.classList.contains("is-single-channel"), true);
  assert.strictEqual(epgGrid.classList.contains("layout-horizontal"), true);
  assert.strictEqual(channelsContainer.children.length, 2);
  assert.strictEqual(
    channelsContainer.children[0].classList.contains("day-row-wrapper"),
    true,
  );
  assert.ok(channelsContainer.children[0].querySelector(".channel-row-programmes"));

  // 3. Preserve scroll option inside single-channel view
  viewport.scrollLeft = 420;
  viewport.scrollTop = 160;
  renderEPG({ preserveScroll: true });
  await flushAsync();
  assert.strictEqual(viewport.scrollLeft, 420);
  assert.strictEqual(viewport.scrollTop, 160);

  // 4. Returning to normal multi-channel grid removes is-single-channel and restores virtual canvas
  state.activeSingleChannelId = null;
  state.currentLayout = "vertical";
  renderEPG();
  await flushAsync();

  assert.strictEqual(epgGrid.classList.contains("is-single-channel"), false);
  assert.strictEqual(
    channelsContainer.children[0].classList.contains("virtual-channels-canvas"),
    true,
  );
}

await testSingleChannelVerticalAndHorizontal();
console.log("All single-channel view tests passed!");
