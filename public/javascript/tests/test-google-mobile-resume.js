import assert from "node:assert";
import { createGoogleResumeHandler } from "../google/google-mobile-resume.js";

async function runTests() {
  // 1. Hidden document ignores resume
  {
    let called = false;
    const handle = createGoogleResumeHandler({
      isVisible: () => false,
      isLoginInProgress: () => true,
      isLoggedIn: () => true,
      checkAuthStatus: async () => {
        called = true;
        return { loggedIn: true };
      },
      onAuthRecovered: async () => {},
      syncCalendarEvents: async () => {},
    });
    const res = await handle();
    assert.strictEqual(res.action, "ignored");
    assert.strictEqual(called, false);
  }

  // 2. Pending OAuth login recovers when session completed in Custom Tabs
  {
    let recovered = null;
    const handle = createGoogleResumeHandler({
      isVisible: () => true,
      isLoginInProgress: () => true,
      isLoggedIn: () => false,
      checkAuthStatus: async () => ({
        loggedIn: true,
        profile: { email: "user@example.com" },
      }),
      onAuthRecovered: async (st) => {
        recovered = st;
      },
      syncCalendarEvents: async () => {
        throw new Error("Should not sync calendar before recovery completes");
      },
    });
    const res = await handle();
    assert.strictEqual(res.action, "auth_recovered");
    assert.deepStrictEqual(recovered, {
      loggedIn: true,
      profile: { email: "user@example.com" },
    });
  }

  // 3. Pending OAuth login still pending if user cancelled or hasn't finished
  {
    let recovered = false;
    const handle = createGoogleResumeHandler({
      isVisible: () => true,
      isLoginInProgress: () => true,
      isLoggedIn: () => false,
      checkAuthStatus: async () => ({ loggedIn: false }),
      onAuthRecovered: async () => {
        recovered = true;
      },
      syncCalendarEvents: async () => {},
    });
    const res = await handle();
    assert.strictEqual(res.action, "login_still_pending");
    assert.strictEqual(recovered, false);
  }

  // 4. Logged in syncs calendar once and throttles for 15 min
  {
    let now = 1000;
    let syncCount = 0;
    const handle = createGoogleResumeHandler({
      isVisible: () => true,
      isLoginInProgress: () => false,
      isLoggedIn: () => true,
      checkAuthStatus: async () => ({ loggedIn: true }),
      onAuthRecovered: async () => {},
      syncCalendarEvents: async () => {
        syncCount++;
      },
      nowMs: () => now,
      minSyncIntervalMs: 15 * 60 * 1000,
    });

    const first = await handle();
    assert.strictEqual(first.action, "calendar_synced");
    assert.strictEqual(syncCount, 1);

    now += 5 * 60 * 1000;
    const second = await handle();
    assert.strictEqual(second.action, "throttled");
    assert.strictEqual(syncCount, 1);

    now += 11 * 60 * 1000;
    const third = await handle();
    assert.strictEqual(third.action, "calendar_synced");
    assert.strictEqual(syncCount, 2);
  }

  // 5. Logged out and not logging in is a no-op
  {
    let synced = false;
    const handle = createGoogleResumeHandler({
      isVisible: () => true,
      isLoginInProgress: () => false,
      isLoggedIn: () => false,
      checkAuthStatus: async () => ({ loggedIn: false }),
      onAuthRecovered: async () => {},
      syncCalendarEvents: async () => {
        synced = true;
      },
    });
    const res = await handle();
    assert.strictEqual(res.action, "noop");
    assert.strictEqual(synced, false);
  }

  console.log("All google-mobile-resume tests passed!");
}

await runTests();
