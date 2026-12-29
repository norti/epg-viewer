import assert from "node:assert";
import {
  classifyAndroidViewport,
  getDefaultAndroidGridCols,
  clampAndroidGridCols,
  computeAndroidColWidthPx,
} from "../mobile/mobile-viewport.js";

assert.strictEqual(classifyAndroidViewport(411, 891), "phone-portrait");
assert.strictEqual(classifyAndroidViewport(891, 411), "phone-landscape");
assert.strictEqual(classifyAndroidViewport(800, 1280), "tablet-portrait");
assert.strictEqual(classifyAndroidViewport(1280, 800), "tablet-landscape");

assert.strictEqual(getDefaultAndroidGridCols("phone-portrait"), 1);
assert.strictEqual(getDefaultAndroidGridCols("phone-landscape"), 3);
assert.strictEqual(getDefaultAndroidGridCols("tablet-portrait"), 3);
assert.strictEqual(getDefaultAndroidGridCols("tablet-landscape"), 4);

assert.strictEqual(clampAndroidGridCols(0, "tablet-landscape"), 4);
assert.strictEqual(clampAndroidGridCols(7, "tablet-landscape"), 4);
assert.strictEqual(clampAndroidGridCols(2, "phone-landscape"), 2);
assert.strictEqual(clampAndroidGridCols("5", "tablet-landscape"), 5);
assert.strictEqual(clampAndroidGridCols(undefined, "tablet-portrait"), 3);

const phoneLandCol = computeAndroidColWidthPx(891, 54, 3, 37);
assert.ok(phoneLandCol >= 200 && phoneLandCol <= 420, `unexpected phoneLandCol=${phoneLandCol}`);

const tabletLandCol = computeAndroidColWidthPx(1280, 54, 5, 0);
assert.ok(tabletLandCol >= 200 && tabletLandCol <= 420, `unexpected tabletLandCol=${tabletLandCol}`);

console.log("test-mobile-viewport.js: all assertions passed!");
