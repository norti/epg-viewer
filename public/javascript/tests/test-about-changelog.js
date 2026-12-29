import assert from "node:assert";
import { setLanguageForTesting } from "../application/i18n.js";
import { partitionAboutReleases, renderAboutChangelog } from "../application/updater.js";

function makeMockElement(tag) {
  const classes = new Set();
  const attrs = new Map();
  const children = [];
  let _className = "";
  const el = {
    tagName: tag.toUpperCase(),
    id: "",
    type: "",
    dataset: {},
    get className() {
      return _className;
    },
    set className(v) {
      _className = String(v);
      classes.clear();
      _className
        .split(/\s+/)
        .filter(Boolean)
        .forEach((c) => classes.add(c));
    },
    textContent: "",
    _innerHTML: "",
    get innerHTML() {
      return this._innerHTML;
    },
    set innerHTML(v) {
      this._innerHTML = String(v);
      if (v === "") children.length = 0;
    },
    children,
    setAttribute(k, v) {
      attrs.set(k, String(v));
    },
    getAttribute(k) {
      return attrs.get(k) ?? null;
    },
    appendChild(child) {
      children.push(child);
      return child;
    },
    querySelector(sel) {
      const cls = sel.startsWith(".") ? sel.slice(1) : null;
      if (!cls) return null;
      for (const c of children) {
        if (c.classList?.contains(cls)) return c;
        const nested = c.querySelector?.(sel);
        if (nested) return nested;
      }
      return null;
    },
    querySelectorAll(sel) {
      const cls = sel.startsWith(".") ? sel.slice(1) : null;
      if (!cls) return [];
      const out = [];
      for (const c of children) {
        if (c.classList?.contains(cls)) out.push(c);
        if (c.querySelectorAll) out.push(...c.querySelectorAll(sel));
      }
      return out;
    },
    classList: {
      add: (...cls) => cls.forEach((c) => classes.add(c)),
      remove: (...cls) => cls.forEach((c) => classes.delete(c)),
      toggle: (c, force) => {
        const next = force === undefined ? !classes.has(c) : !!force;
        if (next) classes.add(c);
        else classes.delete(c);
        return next;
      },
      contains: (c) => classes.has(c),
    },
    onclick: null,
  };
  return el;
}

const sampleReleases = [
  { version: "1.3.5", pubDate: "2026-12-08T12:00:00Z", items: ["Current item A", "Current item B"] },
  { version: "1.3.0", pubDate: "2026-12-06T19:18:42Z", items: ["Android release"] },
  { version: "1.2.1", pubDate: "2026-12-04T19:50:58Z", items: ["TMDB fallback"] },
  { version: "1.0.0", pubDate: "2026-11-25T20:02:40Z", items: ["Initial release"] },
];

// 1. partitionAboutReleases selects current version fixed and all older versions newest-first
{
  const { currentRelease, previousReleases } = partitionAboutReleases(
    [sampleReleases[3], sampleReleases[1], sampleReleases[0], sampleReleases[2]],
    "1.3.5",
  );
  assert.strictEqual(currentRelease.version, "1.3.5");
  assert.deepStrictEqual(
    previousReleases.map((r) => r.version),
    ["1.3.0", "1.2.1", "1.0.0"],
  );
}

// 2. partitionAboutReleases excludes newer remote versions so installed version stays fixed as current
{
  const withNewer = [
    { version: "1.4.0", pubDate: "2026-12-20T00:00:00Z", items: ["Future"] },
    ...sampleReleases,
  ];
  const { currentRelease, previousReleases } = partitionAboutReleases(withNewer, "1.3.5");
  assert.strictEqual(currentRelease.version, "1.3.5");
  assert.deepStrictEqual(
    previousReleases.map((r) => r.version),
    ["1.3.0", "1.2.1", "1.0.0"],
  );
}

// 3. DOM rendering: current version fixed, previous versions collapsed by default and toggleable
{
  setLanguageForTesting("english");
  const metaEl = makeMockElement("span");
  const listEl = makeMockElement("ul");
  const prevEl = makeMockElement("div");
  const currentWrapEl = makeMockElement("div");
  const currentToggleBtn = makeMockElement("button");
  const currentChevronEl = makeMockElement("span");
  prevEl.classList.add("u-hidden");

  globalThis.document = {
    createElement: (tag) => makeMockElement(tag),
    getElementById: (id) => {
      if (id === "aboutChangelogMeta") return metaEl;
      if (id === "aboutChangelogList") return listEl;
      if (id === "aboutPreviousChangelogs") return prevEl;
      if (id === "aboutCurrentRelease") return currentWrapEl;
      if (id === "aboutCurrentChangelogToggle") return currentToggleBtn;
      if (id === "aboutCurrentChangelogChevron") return currentChevronEl;
      return null;
    },
  };

  renderAboutChangelog(sampleReleases, "1.3.5");

  assert.ok(metaEl.textContent.startsWith("v1.3.5"));
  assert.strictEqual(listEl.children.length, 2);
  assert.strictEqual(listEl.children[0].textContent, "Current item A");
  assert.strictEqual(prevEl.classList.contains("u-hidden"), false);

  // Current release starts expanded and can be collapsed/re-expanded
  assert.strictEqual(currentWrapEl.classList.contains("is-collapsed"), false);
  assert.strictEqual(currentToggleBtn.getAttribute("aria-expanded"), "true");
  currentToggleBtn.onclick();
  assert.strictEqual(currentWrapEl.classList.contains("is-collapsed"), true);
  assert.strictEqual(currentToggleBtn.getAttribute("aria-expanded"), "false");
  currentToggleBtn.onclick();
  assert.strictEqual(currentWrapEl.classList.contains("is-collapsed"), false);
  assert.strictEqual(currentToggleBtn.getAttribute("aria-expanded"), "true");

  const prevItems = prevEl.querySelectorAll(".about-prev-release");
  assert.strictEqual(prevItems.length, 3);
  assert.deepStrictEqual(
    prevItems.map((el) => el.dataset.version),
    ["1.3.0", "1.2.1", "1.0.0"],
  );
  // All previous releases start collapsed
  for (const item of prevItems) {
    assert.strictEqual(item.classList.contains("is-collapsed"), true);
    const btn = item.querySelector(".about-prev-release-toggle");
    assert.strictEqual(btn.getAttribute("aria-expanded"), "false");
  }

  // Click first previous release to expand it
  const firstBtn = prevItems[0].querySelector(".about-prev-release-toggle");
  firstBtn.onclick();
  assert.strictEqual(prevItems[0].classList.contains("is-collapsed"), false);
  assert.strictEqual(firstBtn.getAttribute("aria-expanded"), "true");
  assert.strictEqual(prevItems[1].classList.contains("is-collapsed"), true);

  // Toggle all expands every previous release, second click collapses all
  const toggleAllBtn = prevEl.querySelector(".about-prev-toggle-all-btn");
  toggleAllBtn.onclick();
  for (const item of prevItems) {
    assert.strictEqual(item.classList.contains("is-collapsed"), false);
  }
  toggleAllBtn.onclick();
  for (const item of prevItems) {
    assert.strictEqual(item.classList.contains("is-collapsed"), true);
  }
}

console.log("test-about-changelog.js: all assertions passed!");
