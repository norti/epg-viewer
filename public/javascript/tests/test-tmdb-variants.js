import assert from "node:assert";
import { state, setInvokeForTesting } from "../application/state.js";
import { setLanguageForTesting } from "../application/i18n.js";
import {
  getModalTitleVariants,
  renderTmdbDetailsInModal,
  resetModalTmdbUi,
  openFixOverlay,
} from "../tmdb/tmdb.js";

function makeMockElement(id) {
  const classes = new Set();
  const children = [];
  const attrs = new Map();
  return {
    id,
    style: {},
    dataset: {},
    textContent: "",
    innerHTML: "",
    src: "",
    value: "",
    title: "",
    onclick: null,
    oninput: null,
    onkeydown: null,
    setAttribute: (k, v) => attrs.set(k, v),
    getAttribute: (k) => attrs.get(k) ?? null,
    removeAttribute: (k) => attrs.delete(k),
    focus: () => {},
    select: () => {},
    children,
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
    addEventListener: () => {},
    appendChild(child) {
      const idx = children.indexOf(child);
      if (idx !== -1) children.splice(idx, 1);
      children.push(child);
      return child;
    },
  };
}

function setupTmdbTestEnv(initialLang = "hungarian") {
  const elements = new Map();
  const getEl = (id) => {
    if (!elements.has(id)) elements.set(id, makeMockElement(id));
    return elements.get(id);
  };

  const invokeCalls = [];

  setLanguageForTesting(initialLang, {
    badge_hu: "Magyar:",
    badge_en: "Angol:",
    badge_orig: "Eredeti:",
    media_type_tv: "Sorozat",
    media_type_movie: "Film",
    modal_no_desc: "Nincs leírás",
    tmdb_restore_source_lang_title: "Eredeti forrás nyelvének visszaállítása",
  });

  state.currentModalTitle = "MacGyver";
  state.currentModalDesc = "";
  state.currentModalChannel = null;
  state.currentModalFetchIndex = 0;
  state.currentSourceId = "src1";
  state.sources = [{ id: "src1", countryCode: "AT" }];

  globalThis.window = {};
  globalThis.document = {
    getElementById: getEl,
    querySelector: () => null,
    createElement: (tag) => makeMockElement(tag),
  };
  globalThis.requestAnimationFrame = (fn) => fn();

  setInvokeForTesting(async (cmd, args) => {
    invokeCalls.push({ cmd, args });
    if (cmd === "get_tmdb_details_for_lang") {
      return {
        tmdbId: args.tmdbId,
        mediaType: args.mediaType,
        posterPath: `/poster-${args.lang}.jpg`,
        overview: `Overview in ${args.lang}`,
      };
    }
    if (cmd === "cache_logo") {
      return `cached:${args.url}`;
    }
    return null;
  });

  return { getEl, invokeCalls };
}

function testMacGyverHungarianApp() {
  const { getEl } = setupTmdbTestEnv("hungarian");
  const tmdbData = {
    tmdbId: 67133,
    mediaType: "tv",
    title: "MacGyver",
    huTitle: "MacGyver",
    enTitle: "MacGyver",
    originalTitle: "MacGyver",
    originalLanguage: "en",
    overview: "Magyar leírás",
  };

  const variants = getModalTitleVariants(tmdbData, "hungarian");
  assert.deepStrictEqual(
    Array.from(variants, (v) => [v.slot, v.tmdbLang, v.title]),
    [
      ["hu", "hu-HU", "MacGyver"],
      ["en", "en-US", "MacGyver"],
      ["orig", "en-US", "MacGyver"],
    ],
  );

  renderTmdbDetailsInModal(tmdbData, { activeLang: "hu-HU" });
  const row = getEl("modalTitleVariants");
  assert.strictEqual(row.classList.contains("u-hidden"), false);
  assert.deepStrictEqual(
    row.children.map((el) => el.id),
    ["modalHuTitleBadge", "modalEnTitleBadge", "modalOrigTitleBadge"],
  );
  assert.strictEqual(getEl("modalHuTitleBadge").classList.contains("u-hidden"), false);
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("u-hidden"), false);
  assert.strictEqual(getEl("modalOrigTitleBadge").classList.contains("u-hidden"), false);
  assert.strictEqual(getEl("modalHuTitleBadge").classList.contains("active"), true);
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("active"), false);
}

async function testSameTitleDifferentOriginalLangSwitch() {
  const { getEl, invokeCalls } = setupTmdbTestEnv("hungarian");
  const tmdbData = {
    tmdbId: 70523,
    mediaType: "tv",
    title: "Dark",
    huTitle: "Dark",
    enTitle: "Dark",
    originalTitle: "Dark",
    originalLanguage: "de",
    overview: "Magyar leírás",
  };

  renderTmdbDetailsInModal(tmdbData, { activeLang: "hu-HU" });
  await getEl("modalEnTitleBadge").onclick();
  assert.strictEqual(
    getEl("modalTmdbOverviewText").textContent,
    "Overview in en-US",
  );
  assert.strictEqual(
    getEl("modalPoster").src,
    "cached:https://image.tmdb.org/t/p/w500/poster-en-US.jpg",
  );
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("active"), true);
  assert.strictEqual(getEl("modalHuTitleBadge").classList.contains("active"), false);

  await getEl("modalOrigTitleBadge").onclick();
  assert.strictEqual(
    getEl("modalTmdbOverviewText").textContent,
    "Overview in de-DE",
  );
  assert.strictEqual(
    getEl("modalPoster").src,
    "cached:https://image.tmdb.org/t/p/w500/poster-de-DE.jpg",
  );
  assert.strictEqual(getEl("modalOrigTitleBadge").classList.contains("active"), true);
  assert.strictEqual(invokeCalls[invokeCalls.length - 2].args.lang, "de-DE");
}

function testMissingHuTitleAndMissingOriginalTitle() {
  setupTmdbTestEnv("hungarian");

  // German-fetched show where /translations had no HU title override
  const noHu = getModalTitleVariants(
    {
      title: "Stirb langsam",
      huTitle: null,
      enTitle: "Die Hard",
      originalTitle: "Die Hard",
      originalLanguage: "en",
    },
    "hungarian",
  );
  assert.deepStrictEqual(
    Array.from(noHu, (v) => [v.slot, v.tmdbLang, v.title]),
    [
      ["hu", "hu-HU", "Die Hard"],
      ["en", "en-US", "Die Hard"],
      ["orig", "en-US", "Die Hard"],
    ],
  );

  // Show without originalTitle -> only app lang + English
  const noOrig = getModalTitleVariants(
    {
      title: "Híradó",
      huTitle: "Híradó",
      enTitle: "News",
      originalTitle: null,
      originalLanguage: null,
    },
    "hungarian",
  );
  assert.deepStrictEqual(
    Array.from(noOrig, (v) => [v.slot, v.tmdbLang, v.title]),
    [
      ["hu", "hu-HU", "Híradó"],
      ["en", "en-US", "News"],
    ],
  );
}

function testEnglishAppLanguage() {
  const { getEl } = setupTmdbTestEnv("english");
  const tmdbData = {
    tmdbId: 71446,
    mediaType: "tv",
    title: "Money Heist",
    huTitle: "A nagy pénzrablás",
    enTitle: "Money Heist",
    originalTitle: "La casa de papel",
    originalLanguage: "es",
    overview: "English overview",
  };

  const variants = getModalTitleVariants(tmdbData, "english");
  assert.deepStrictEqual(
    Array.from(variants, (v) => [v.slot, v.tmdbLang, v.title]),
    [
      ["en", "en-US", "Money Heist"],
      ["orig", "es-ES", "La casa de papel"],
    ],
  );

  renderTmdbDetailsInModal(tmdbData, { activeLang: "en-US" });
  assert.strictEqual(getEl("modalHuTitleBadge").classList.contains("u-hidden"), true);
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("u-hidden"), false);
  assert.strictEqual(getEl("modalOrigTitleBadge").classList.contains("u-hidden"), false);
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("active"), true);
}

function testFixOverlayShowsOriginalProgramContext() {
  const { getEl } = setupTmdbTestEnv("hungarian");
  state.currentModalTitle = "MacGyver";
  state.currentModalDesc = "Angus MacGyver zseniális trükkökkel old meg veszélyes küldetéseket.";

  openFixOverlay();
  assert.strictEqual(getEl("modalFixProgramContext").classList.contains("u-hidden"), false);
  assert.strictEqual(getEl("modalFixProgramTitle").textContent, "MacGyver");
  assert.strictEqual(
    getEl("modalFixProgramDesc").textContent,
    "Angus MacGyver zseniális trükkökkel old meg veszélyes küldetéseket.",
  );
  assert.strictEqual(getEl("modalFixProgramDesc").classList.contains("is-empty"), false);

  // Empty description falls back to localized modal_no_desc with muted style
  state.currentModalDesc = "   ";
  openFixOverlay();
  assert.strictEqual(getEl("modalFixProgramDesc").textContent, "Nincs leírás");
  assert.strictEqual(getEl("modalFixProgramDesc").classList.contains("is-empty"), true);
}

async function testModalTitleRestoresSourceLanguage() {
  // 1. German source (DE -> de-DE) with English movie (no de-DE variant badge)
  const { getEl, invokeCalls } = setupTmdbTestEnv("hungarian");
  state.sources = [{ id: "magenta", countryCode: "DE" }];
  state.currentSourceId = "magenta";
  state.currentModalTitle = "Beverly Hills Cop III";

  const tmdbData = {
    tmdbId: 306,
    mediaType: "movie",
    title: "Beverly Hills Cop III",
    huTitle: "Beverly Hills-i zsaru 3.",
    enTitle: "Beverly Hills Cop III",
    originalTitle: "Beverly Hills Cop III",
    originalLanguage: "en",
    posterPath: "/poster-de-DE.jpg",
    overview: "Deutsche Beschreibung",
  };

  renderTmdbDetailsInModal(tmdbData, { activeLang: "de-DE" });
  const modalTitleEl = getEl("modalTitle");
  assert.strictEqual(modalTitleEl.classList.contains("modal-title--interactive"), true);
  assert.strictEqual(modalTitleEl.getAttribute("role"), "button");
  assert.strictEqual(modalTitleEl.getAttribute("tabindex"), "0");

  // Switch to Hungarian
  await getEl("modalHuTitleBadge").onclick();
  assert.strictEqual(getEl("modalHuTitleBadge").classList.contains("active"), true);
  assert.strictEqual(getEl("modalTmdbOverviewText").textContent, "Overview in hu-HU");
  assert.strictEqual(
    getEl("modalPoster").src,
    "cached:https://image.tmdb.org/t/p/w500/poster-hu-HU.jpg",
  );

  // Clicking the programme's original EPG title restores de-DE overview + poster and clears badge active state
  await modalTitleEl.onclick();
  assert.strictEqual(getEl("modalTmdbOverviewText").textContent, "Overview in de-DE");
  assert.strictEqual(
    getEl("modalPoster").src,
    "cached:https://image.tmdb.org/t/p/w500/poster-de-DE.jpg",
  );
  assert.strictEqual(getEl("modalHuTitleBadge").classList.contains("active"), false);
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("active"), false);
  assert.strictEqual(getEl("modalOrigTitleBadge").classList.contains("active"), false);
  const lastLangCall = [...invokeCalls].reverse().find((c) => c.cmd === "get_tmdb_details_for_lang");
  assert.strictEqual(lastLangCall.args.lang, "de-DE");

  // Reset clears interactivity when no TMDB match is present
  resetModalTmdbUi();
  assert.strictEqual(modalTitleEl.classList.contains("modal-title--interactive"), false);
  assert.strictEqual(modalTitleEl.onclick, null);
  assert.strictEqual(modalTitleEl.getAttribute("role"), null);

  // 2. Hungarian source (HU -> hu-HU): clicking #modalTitle restores hu-HU and marks HU badge active
  state.sources = [{ id: "musortv", countryCode: "HU" }];
  state.currentSourceId = "musortv";
  renderTmdbDetailsInModal(tmdbData, { activeLang: "hu-HU" });
  await getEl("modalEnTitleBadge").onclick();
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("active"), true);
  await modalTitleEl.onclick();
  assert.strictEqual(getEl("modalTmdbOverviewText").textContent, "Overview in hu-HU");
  assert.strictEqual(getEl("modalHuTitleBadge").classList.contains("active"), true);
  assert.strictEqual(getEl("modalEnTitleBadge").classList.contains("active"), false);
}

(async () => {
  testMacGyverHungarianApp();
  await testSameTitleDifferentOriginalLangSwitch();
  testMissingHuTitleAndMissingOriginalTitle();
  testEnglishAppLanguage();
  testFixOverlayShowsOriginalProgramContext();
  await testModalTitleRestoresSourceLanguage();
  console.log("All TMDB title variant tests passed!");
})();
