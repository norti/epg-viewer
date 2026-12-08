import assert from "node:assert";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { setInvokeForTesting } from "../application/state.js";
import { setLanguageForTesting } from "../application/i18n.js";
import { attachToModal, detachFromModal } from "../trakt/trakt-ui.js";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const indexHtml = fs.readFileSync(
  path.resolve(__dirname, "../../index.html"),
  "utf8",
);

function makeMockElement(id) {
  const classes = new Set();
  return {
    id,
    innerHTML: "",
    textContent: "",
    title: "",
    className: "",
    onclick: null,
    disabled: false,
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
  };
}

function testHtmlMarkupOrderAndRemoval() {
  const badgesRowMatch = indexHtml.match(
    /<div class="modal-badges-row">([\s\S]*?)<\/div>\s*<div\s+class="modal-title-variants/,
  );
  assert.ok(badgesRowMatch, "modal-badges-row should exist in index.html");
  const rowHtml = badgesRowMatch[1];

  const timeIdx = rowHtml.indexOf('id="modalTime"');
  const mediaIdx = rowHtml.indexOf('id="modalMediaBadge"');
  const tmdbRatingIdx = rowHtml.indexOf('id="modalRatingBadge"');
  const traktRatingIdx = rowHtml.indexOf('id="modalTraktRatingBadge"');
  const yearIdx = rowHtml.indexOf('id="modalYearBadge"');

  assert.ok(timeIdx !== -1, "modalTime should be in modal-badges-row");
  assert.ok(mediaIdx > timeIdx, "modalMediaBadge should follow modalTime");
  assert.ok(
    tmdbRatingIdx > mediaIdx,
    "modalRatingBadge should follow modalMediaBadge",
  );
  assert.ok(
    traktRatingIdx > tmdbRatingIdx,
    "modalTraktRatingBadge should be placed right next to modalRatingBadge",
  );
  assert.ok(
    yearIdx > traktRatingIdx,
    "modalYearBadge should follow modalTraktRatingBadge",
  );

  assert.strictEqual(
    indexHtml.includes('id="modalTraktSection"'),
    false,
    "legacy modalTraktSection box should be removed",
  );
  assert.strictEqual(
    indexHtml.includes('id="modalTraktBadges"'),
    false,
    "legacy modalTraktBadges container should be removed",
  );
}

async function testAttachAndDetachTraktRatingBadge() {
  const elements = new Map();
  const getEl = (id) => {
    if (!elements.has(id)) elements.set(id, makeMockElement(id));
    return elements.get(id);
  };

  const modalOverlay = getEl("modalOverlay");
  modalOverlay.classList.add("active");
  const ratingBadge = getEl("modalTraktRatingBadge");
  ratingBadge.classList.add("u-hidden");

  setLanguageForTesting("hungarian", {
    trakt_watchlist_add: "Watchlistre",
    trakt_watchlist_added: "Watchlisten",
  });

  globalThis.window = {
    matchMedia: () => ({ matches: false }),
  };
  globalThis.document = {
    getElementById: getEl,
    body: makeMockElement("body"),
  };

  setInvokeForTesting(async (cmd) => {
    if (cmd === "trakt_resolve_for_title") {
      return {
        traktId: 123,
        tmdbId: 456,
        mediaType: "movie",
        title: "Inception",
        rating: 8.43,
        votes: 2450,
        status: "released",
        network: "",
        onWatchlist: false,
        loggedIn: false,
      };
    }
    return null;
  });

  await attachToModal({
    title: "Inception",
    tmdbId: 456,
    mediaType: "movie",
    tmdbData: { tmdbId: 456, mediaType: "movie" },
  });

  assert.strictEqual(
    ratingBadge.classList.contains("u-hidden"),
    false,
    "Trakt rating badge should become visible when rating > 0",
  );
  assert.ok(
    ratingBadge.innerHTML.includes("8.4 / 10 (2.5k)"),
    `Expected formatted rating and votes, got: ${ratingBadge.innerHTML}`,
  );
  assert.strictEqual(
    ratingBadge.innerHTML.toLowerCase().includes("released"),
    false,
    "Released/status text must not be rendered in the badge",
  );

  detachFromModal();
  assert.strictEqual(
    ratingBadge.classList.contains("u-hidden"),
    true,
    "detachFromModal should hide the Trakt rating badge",
  );
  assert.strictEqual(ratingBadge.innerHTML, "");
}

testHtmlMarkupOrderAndRemoval();
await testAttachAndDetachTraktRatingBadge();
console.log("All modal Trakt badge tests passed!");
