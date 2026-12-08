import assert from "node:assert";
import { createBackHandler } from "../mobile/mobile-back-stack.js";

function runTests() {
  // 1. Priority ordering: highest overlay closes first
  {
    const calls = [];
    const active = new Set([
      "customConfirmOverlay",
      "restoreOptionsOverlay",
      "logoSearchModal",
      "missingLogosModal",
      "channelEditModalOverlay",
      "mobileLightboxOverlay",
      "mobileChannelSheetOverlay",
      "modalOverlay",
      "favoritesModalOverlay",
      "settingsOverlay",
    ]);
    const visible = new Set([
      "customConfirmCancelBtn",
      "modalFixOverlay",
      "googleCalendarDropdownMenu",
    ]);
    let searchActive = true;
    let traktActive = true;
    let multiDayActive = true;
    let now = 1000;

    const handle = createBackHandler({
      isOverlayActive: (id) => active.has(id),
      isVisible: (id) => visible.has(id),
      clickButton: (id) => {
        calls.push(`click:${id}`);
        if (id === "customConfirmCancelBtn") active.delete("customConfirmOverlay");
        if (id === "restoreOptionsCancelBtn") active.delete("restoreOptionsOverlay");
        if (id === "logoSearchClose") active.delete("logoSearchModal");
        if (id === "missingLogosClose") active.delete("missingLogosModal");
        if (id === "channelEditCloseBtn") active.delete("channelEditModalOverlay");
        if (id === "modalClose") active.delete("modalOverlay");
        if (id === "favoritesModalClose") active.delete("favoritesModalOverlay");
        if (id === "settingsClose") active.delete("settingsOverlay");
      },
      closeLightbox: () => {
        calls.push("lightbox");
        active.delete("mobileLightboxOverlay");
      },
      closeFixOverlay: () => {
        calls.push("fixOverlay");
        visible.delete("modalFixOverlay");
      },
      closeChannelSheet: () => {
        calls.push("channelSheet");
        active.delete("mobileChannelSheetOverlay");
      },
      closeGoogleCalendarDropdown: () => {
        calls.push("googleCalDropdown");
        visible.delete("googleCalendarDropdownMenu");
      },
      hasActiveSearch: () => searchActive,
      clearSearch: () => {
        calls.push("clearSearch");
        searchActive = false;
      },
      isTraktMode: () => traktActive,
      exitTraktMode: () => {
        calls.push("exitTrakt");
        traktActive = false;
      },
      hasMultiDayChannel: () => multiDayActive,
      exitMultiDayChannel: () => {
        calls.push("exitMultiDay");
        multiDayActive = false;
      },
      showExitToast: () => calls.push("toast"),
      nowMs: () => now,
      exitWindowMs: 2000,
    });

    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);
    assert.strictEqual(handle(), true);

    assert.deepStrictEqual(calls, [
      "click:customConfirmCancelBtn",
      "click:restoreOptionsCancelBtn",
      "click:logoSearchClose",
      "click:missingLogosClose",
      "click:channelEditCloseBtn",
      "lightbox",
      "fixOverlay",
      "channelSheet",
      "click:modalClose",
      "click:favoritesModalClose",
      "googleCalDropdown",
      "click:settingsClose",
      "clearSearch",
      "exitTrakt",
      "exitMultiDay",
    ]);

    // Home screen: 1st press shows toast & handles Back (true)
    assert.strictEqual(handle(), true);
    assert.strictEqual(calls[calls.length - 1], "toast");

    // Press after >2000ms resets window & shows toast again (true)
    now += 2500;
    assert.strictEqual(handle(), true);
    assert.strictEqual(calls.filter((c) => c === "toast").length, 2);

    // 2nd press within 2000ms returns false so Android minimizes/exits
    now += 500;
    assert.strictEqual(handle(), false);
  }

  console.log("All mobile-back-stack tests passed!");
}

runTests();
