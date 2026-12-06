import assert from "node:assert";
import { setLanguageForTesting } from "../application/i18n.js";
import {
  clampZoomScale,
  clampPanOffset,
  computePinchScale,
  openMobilePosterLightbox,
  closeMobilePosterLightbox,
  isMobileLightboxOpen,
} from "../mobile/mobile-lightbox.js";

function makeMockEl(tag = "div") {
  const classes = new Set();
  const children = [];
  const attrs = new Map();
  let _id = "";
  let _innerHTML = "";
  const el = {
    tagName: tag.toUpperCase(),
    children,
    style: { transform: "" },
    clientWidth: 360,
    clientHeight: 640,
    src: "",
    textContent: "",
    title: "",
    onclick: null,
    get id() {
      return _id;
    },
    set id(v) {
      _id = String(v);
    },
    set className(v) {
      classes.clear();
      String(v)
        .split(/\s+/)
        .filter(Boolean)
        .forEach((c) => classes.add(c));
    },
    get className() {
      return Array.from(classes).join(" ");
    },
    get innerHTML() {
      return _innerHTML;
    },
    set innerHTML(v) {
      _innerHTML = String(v);
    },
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
    addEventListener() {},
    querySelector(sel) {
      if (sel.startsWith("#")) {
        return el._byId?.get(sel.slice(1)) || null;
      }
      return null;
    },
    classList: {
      add: (...cls) => cls.forEach((c) => classes.add(c)),
      remove: (...cls) => cls.forEach((c) => classes.delete(c)),
      toggle: (c, f) => {
        const next = f === undefined ? !classes.has(c) : !!f;
        if (next) classes.add(c);
        else classes.delete(c);
        return next;
      },
      contains: (c) => classes.has(c),
    },
  };
  return el;
}

function setupMockDom() {
  const byId = new Map();
  const body = makeMockEl("body");
  body.appendChild = (overlay) => {
    body.children.push(overlay);
    if (overlay.id === "mobileLightboxOverlay") {
      byId.set("mobileLightboxOverlay", overlay);
      for (const id of [
        "mobileLightboxTitle",
        "mobileLightboxClose",
        "mobileLightboxStage",
        "mobileLightboxLoader",
        "mobileLightboxImg",
        "mobileLightboxHint",
      ]) {
        const child = makeMockEl("div");
        child.id = id;
        byId.set(id, child);
      }
      overlay._byId = byId;
    }
    return overlay;
  };
  globalThis.document = {
    body,
    createElement: (tag) => makeMockEl(tag),
    getElementById: (id) => byId.get(id) || null,
  };
  return byId;
}

async function runTests() {
  setLanguageForTesting("hungarian", {
    mobile_lightbox_close: "Bezárás",
    mobile_lightbox_hint: "Dupla koppintás a nagyításhoz • Lehúzás a bezáráshoz",
  });

  // 1. Math helpers
  assert.strictEqual(clampZoomScale(0.2), 1);
  assert.strictEqual(clampZoomScale(2.25), 2.25);
  assert.strictEqual(clampZoomScale(10), 3.5);
  assert.strictEqual(clampZoomScale(NaN), 1);

  assert.strictEqual(clampPanOffset(50, 120), 50);
  assert.strictEqual(clampPanOffset(200, 120), 120);
  assert.strictEqual(clampPanOffset(-250, 120), -120);
  assert.strictEqual(clampPanOffset(30, 0), 0);

  assert.strictEqual(computePinchScale(100, 200, 1), 2);
  assert.strictEqual(computePinchScale(100, 50, 1.5), 1);
  assert.strictEqual(computePinchScale(100, 500, 2), 3.5);
  assert.strictEqual(computePinchScale(0, 100, 1.8), 1.8);

  // 2. DOM lifecycle + async large image resolution & stale guard
  const byId = setupMockDom();
  let resolveSlow;
  let resolveFast;

  openMobilePosterLightbox({
    previewSrc: "http://epgimg.localhost/w500.jpg",
    posterPath: "/first.jpg",
    title: "First Show",
    resolveLargeSrc: () =>
      new Promise((res) => {
        resolveSlow = res;
      }),
  });
  assert.strictEqual(isMobileLightboxOpen(), true);
  assert.strictEqual(byId.get("mobileLightboxTitle").textContent, "First Show");
  assert.strictEqual(
    byId.get("mobileLightboxImg").src,
    "http://epgimg.localhost/w500.jpg",
  );

  // Reopen for a second show before first resolves -> first resolve must be ignored
  openMobilePosterLightbox({
    previewSrc: "http://epgimg.localhost/w500-2.jpg",
    posterPath: "/second.jpg",
    title: "Second Show",
    resolveLargeSrc: () =>
      new Promise((res) => {
        resolveFast = res;
      }),
  });
  resolveSlow("http://epgimg.localhost/orig-1.jpg");
  await Promise.resolve();
  assert.strictEqual(
    byId.get("mobileLightboxImg").src,
    "http://epgimg.localhost/w500-2.jpg",
  );

  resolveFast("http://epgimg.localhost/orig-2.jpg");
  await Promise.resolve();
  assert.strictEqual(
    byId.get("mobileLightboxImg").src,
    "http://epgimg.localhost/orig-2.jpg",
  );

  closeMobilePosterLightbox();
  assert.strictEqual(isMobileLightboxOpen(), false);
  assert.strictEqual(byId.get("mobileLightboxImg").src, "");

  console.log("All mobile-lightbox tests passed!");
}

await runTests();
