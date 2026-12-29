import assert from "node:assert";
import { resolveDefaultLanguage } from "../application/i18n.js";

assert.strictEqual(resolveDefaultLanguage(["hu-HU", "en-US"]), "hungarian");
assert.strictEqual(resolveDefaultLanguage(["hu"]), "hungarian");
assert.strictEqual(resolveDefaultLanguage(["HU_hu"]), "hungarian");
assert.strictEqual(resolveDefaultLanguage(["en-US"]), "english");
assert.strictEqual(resolveDefaultLanguage(["de-DE"]), "english");
assert.strictEqual(resolveDefaultLanguage(["de-DE", "hu-HU"]), "english");
assert.strictEqual(resolveDefaultLanguage([]), "english");
assert.strictEqual(resolveDefaultLanguage(null), "english");

console.log("test-i18n-default-lang.js: all assertions passed!");
