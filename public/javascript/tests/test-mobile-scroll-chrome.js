import assert from "node:assert";
import { createScrollChromeController } from "../mobile/mobile-scroll-chrome.js";

function makeHarness(opts = {}) {
  const events = [];
  const ctrl = createScrollChromeController({
    hideThreshold: 28,
    showThreshold: 14,
    transitionLockMs: 200,
    userInputWindowMs: 1400,
    minOverflowPx: 60,
    onVisibilityChange: (hidden) => events.push(hidden),
    ...opts,
  });
  return { ctrl, events };
}

// 1. Vertical scroll down hides, vertical scroll up shows
{
  const { ctrl, events } = makeHarness();
  const scroller = { id: "stage" };
  let t = 1000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 0,
    scrollHeight: 1200,
    clientHeight: 500,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), false);

  t += 50;
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 20,
    scrollHeight: 1200,
    clientHeight: 500,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), false, "below hideThreshold should not hide");

  t += 50;
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 40,
    scrollHeight: 1200,
    clientHeight: 500,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), true, "reaching hideThreshold should hide");

  // During transition cooldown, upward scroll should not immediately flip back
  t += 100;
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 10,
    scrollHeight: 1200,
    clientHeight: 500,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), true, "should stay hidden during cooldown");

  // After cooldown, scrolling up past showThreshold reveals
  t += 220;
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 50,
    scrollHeight: 1200,
    clientHeight: 500,
    now: t,
  });
  t += 50;
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 34,
    scrollHeight: 1200,
    clientHeight: 500,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), false, "scrolling up past showThreshold should show");
  assert.deepStrictEqual(events, [true, false]);
}

// 2. Top-of-scroll auto-reveal
{
  const { ctrl } = makeHarness();
  const scroller = { id: "stage" };
  let t = 2000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 50, scrollHeight: 1200, clientHeight: 500, now: t });
  t += 50;
  ctrl.handleScroll({ target: scroller, scrollTop: 100, scrollHeight: 1200, clientHeight: 500, now: t });
  assert.strictEqual(ctrl.isHidden(), true);

  t += 400;
  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 95, scrollHeight: 1200, clientHeight: 500, now: t });
  ctrl.handleScroll({ target: scroller, scrollTop: 4, scrollHeight: 1200, clientHeight: 500, now: t + 20 });
  assert.strictEqual(ctrl.isHidden(), false, "reaching near top should reveal chrome");
}

// 3. Programmatic scroll without recent user input is ignored
{
  const { ctrl } = makeHarness();
  const scroller = { id: "vp" };
  const t = 5000;
  ctrl.handleScroll({ target: scroller, scrollTop: 0, scrollHeight: 1500, clientHeight: 500, now: t });
  ctrl.handleScroll({ target: scroller, scrollTop: 300, scrollHeight: 1500, clientHeight: 500, now: t + 50 });
  assert.strictEqual(ctrl.isHidden(), false, "programmatic scroll should not hide chrome");

  ctrl.markUserInput(t + 100);
  ctrl.handleScroll({ target: scroller, scrollTop: 350, scrollHeight: 1500, clientHeight: 500, now: t + 2000 });
  assert.strictEqual(ctrl.isHidden(), false, "scroll outside userInputWindowMs should be ignored");
}

// 4. Horizontal scroll hides/shows when allowHorizontal=true, ignored when false
{
  const { ctrl } = makeHarness();
  const scroller = { id: "epg" };
  let t = 3000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({
    target: scroller,
    scrollLeft: 100,
    scrollWidth: 2000,
    clientWidth: 800,
    scrollHeight: 600,
    clientHeight: 300,
    allowHorizontal: false,
    now: t,
  });
  ctrl.handleScroll({
    target: scroller,
    scrollLeft: 180,
    scrollWidth: 2000,
    clientWidth: 800,
    scrollHeight: 600,
    clientHeight: 300,
    allowHorizontal: false,
    now: t + 40,
  });
  assert.strictEqual(ctrl.isHidden(), false, "horizontal scroll ignored when allowHorizontal=false");

  t += 100;
  ctrl.markUserInput(t);
  ctrl.handleScroll({
    target: scroller,
    scrollLeft: 240,
    scrollWidth: 2000,
    clientWidth: 800,
    scrollHeight: 600,
    clientHeight: 300,
    allowHorizontal: true,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), true, "horizontal scroll hides when allowHorizontal=true");

  t += 350;
  ctrl.markUserInput(t);
  ctrl.handleScroll({
    target: scroller,
    scrollLeft: 210,
    scrollWidth: 2000,
    clientWidth: 800,
    scrollHeight: 600,
    clientHeight: 300,
    allowHorizontal: true,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), false, "opposite horizontal scroll shows chrome");
}

// 5. Reveal still works even when maxTop drops below minOverflowPx after collapsing
{
  const { ctrl } = makeHarness();
  const scroller = { id: "short-after-collapse" };
  let t = 7000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 0, scrollHeight: 400, clientHeight: 320, now: t });
  ctrl.handleScroll({ target: scroller, scrollTop: 50, scrollHeight: 400, clientHeight: 320, now: t + 40 });
  assert.strictEqual(ctrl.isHidden(), true, "should hide when maxTop >= minOverflowPx");

  // Date bar collapses so clientHeight grows and maxTop drops to 40 (< minOverflowPx 60)
  t += 260;
  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 36, scrollHeight: 400, clientHeight: 360, now: t });
  ctrl.handleScroll({ target: scroller, scrollTop: 20, scrollHeight: 400, clientHeight: 360, now: t + 30 });
  assert.strictEqual(ctrl.isHidden(), false, "reveal must not be blocked when maxTop < minOverflowPx");
}

// 6. Diagonal 2D scroll keeps accumY and accumX independent
{
  const { ctrl } = makeHarness();
  const scroller = { id: "epg-2d" };
  let t = 8000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 100,
    scrollLeft: 100,
    scrollHeight: 1200,
    clientHeight: 300,
    scrollWidth: 2000,
    clientWidth: 800,
    allowHorizontal: true,
    now: t,
  });
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 140,
    scrollLeft: 100,
    scrollHeight: 1200,
    clientHeight: 300,
    scrollWidth: 2000,
    clientWidth: 800,
    allowHorizontal: true,
    now: t + 40,
  });
  assert.strictEqual(ctrl.isHidden(), true);

  t += 260;
  ctrl.markUserInput(t);
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 132,
    scrollLeft: 110,
    scrollHeight: 1200,
    clientHeight: 300,
    scrollWidth: 2000,
    clientWidth: 800,
    allowHorizontal: true,
    now: t,
  });
  assert.strictEqual(ctrl.isHidden(), true, "partial diagonal dy=-8 not yet past showThreshold");
  ctrl.handleScroll({
    target: scroller,
    scrollTop: 124,
    scrollLeft: 120,
    scrollHeight: 1200,
    clientHeight: 300,
    scrollWidth: 2000,
    clientWidth: 800,
    allowHorizontal: true,
    now: t + 30,
  });
  assert.strictEqual(ctrl.isHidden(), false, "diagonal dy=-8 twice should reveal without dx canceling accumY");
}

// 7. markTouchStart clears cooldown after >= 80ms for immediate reverse swipe
{
  const { ctrl } = makeHarness({ transitionLockMs: 300 });
  const scroller = { id: "stage" };
  let t = 9000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 0, scrollHeight: 1200, clientHeight: 500, now: t });
  ctrl.handleScroll({ target: scroller, scrollTop: 60, scrollHeight: 1200, clientHeight: 500, now: t + 40 });
  assert.strictEqual(ctrl.isHidden(), true);

  // Within 80ms: lock stays active
  ctrl.markTouchStart(t + 90);
  ctrl.handleScroll({ target: scroller, scrollTop: 30, scrollHeight: 1200, clientHeight: 500, now: t + 95 });
  assert.strictEqual(ctrl.isHidden(), true, "touch within 80ms of flip keeps lock");

  // At >= 80ms after flip (t+40+80 = t+120), still < transitionLockMs (t+340): fresh touch clears lock
  ctrl.markTouchStart(t + 130);
  ctrl.handleScroll({ target: scroller, scrollTop: 30, scrollHeight: 1200, clientHeight: 500, now: t + 140 });
  ctrl.handleScroll({ target: scroller, scrollTop: 10, scrollHeight: 1200, clientHeight: 500, now: t + 160 });
  assert.strictEqual(ctrl.isHidden(), false, "markTouchStart after 80ms should allow immediate reverse swipe");
}

// 8. forceVisible keeps chrome visible and reveals if previously hidden
{
  const { ctrl } = makeHarness();
  const scroller = { id: "stage" };
  let t = 4000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 10, scrollHeight: 1200, clientHeight: 500, now: t });
  ctrl.handleScroll({ target: scroller, scrollTop: 90, scrollHeight: 1200, clientHeight: 500, now: t + 40 });
  assert.strictEqual(ctrl.isHidden(), true);

  ctrl.handleScroll({
    target: scroller,
    scrollTop: 120,
    scrollHeight: 1200,
    clientHeight: 500,
    forceVisible: true,
    now: t + 80,
  });
  assert.strictEqual(ctrl.isHidden(), false, "forceVisible should immediately reveal chrome");
}

// 9. reset() clears hidden state and stored positions
{
  const { ctrl } = makeHarness();
  const scroller = { id: "stage" };
  let t = 6000;

  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 0, scrollHeight: 1200, clientHeight: 500, now: t });
  ctrl.handleScroll({ target: scroller, scrollTop: 80, scrollHeight: 1200, clientHeight: 500, now: t + 40 });
  assert.strictEqual(ctrl.isHidden(), true);

  ctrl.reset({ show: true, now: t + 80 });
  assert.strictEqual(ctrl.isHidden(), false, "reset should restore visibility");

  t += 400;
  ctrl.markUserInput(t);
  ctrl.handleScroll({ target: scroller, scrollTop: 500, scrollHeight: 1200, clientHeight: 500, now: t });
  assert.strictEqual(ctrl.isHidden(), false, "first scroll after reset should only record baseline");
}

console.log("test-mobile-scroll-chrome.js: all assertions passed!");
