import assert from "node:assert";
import { createTraktResumeHandler } from "../trakt/trakt-mobile-resume.js";

async function runTests() {
  // 1. Hidden document ignores resume events
  {
    let checked = false;
    let synced = false;
    const handle = createTraktResumeHandler({
      isVisible: () => false,
      hasActiveDeviceFlow: () => true,
      isEnabled: () => true,
      isLoggedIn: () => true,
      checkAuthStatus: async () => {
        checked = true;
        return { loggedIn: true };
      },
      onLoginSuccess: async () => {},
      onFocusSync: async () => {
        synced = true;
      },
    });
    const res = await handle();
    assert.strictEqual(res.action, "ignored");
    assert.strictEqual(checked, false);
    assert.strictEqual(synced, false);
  }

  // 2. Active device flow + logged in completes login immediately
  {
    let successProfile = null;
    const handle = createTraktResumeHandler({
      isVisible: () => true,
      hasActiveDeviceFlow: () => true,
      isEnabled: () => true,
      isLoggedIn: () => false,
      checkAuthStatus: async () => ({
        loggedIn: true,
        profile: { username: "tester" },
      }),
      onLoginSuccess: async (p) => {
        successProfile = p;
      },
      onFocusSync: async () => {
        throw new Error("Should not trigger focus sync during device flow");
      },
    });
    const res = await handle();
    assert.strictEqual(res.action, "login_completed");
    assert.deepStrictEqual(successProfile, { username: "tester" });
  }

  // 3. Active device flow + still pending stays in login_polled
  {
    let completed = false;
    const handle = createTraktResumeHandler({
      isVisible: () => true,
      hasActiveDeviceFlow: () => true,
      isEnabled: () => true,
      isLoggedIn: () => false,
      checkAuthStatus: async () => ({ loggedIn: false }),
      onLoginSuccess: async () => {
        completed = true;
      },
      onFocusSync: async () => {},
    });
    const res = await handle();
    assert.strictEqual(res.action, "login_polled");
    assert.strictEqual(completed, false);
  }

  // 4. Logged in & enabled triggers focus sync on resume
  {
    let syncCount = 0;
    const handle = createTraktResumeHandler({
      isVisible: () => true,
      hasActiveDeviceFlow: () => false,
      isEnabled: () => true,
      isLoggedIn: () => true,
      checkAuthStatus: async () => ({ loggedIn: true }),
      onLoginSuccess: async () => {},
      onFocusSync: async () => {
        syncCount++;
      },
    });
    const res = await handle();
    assert.strictEqual(res.action, "focus_sync");
    assert.strictEqual(syncCount, 1);
  }

  // 5. Disabled or logged out is a no-op
  {
    let synced = false;
    const handle = createTraktResumeHandler({
      isVisible: () => true,
      hasActiveDeviceFlow: () => false,
      isEnabled: () => true,
      isLoggedIn: () => false,
      checkAuthStatus: async () => ({ loggedIn: false }),
      onLoginSuccess: async () => {},
      onFocusSync: async () => {
        synced = true;
      },
    });
    const res = await handle();
    assert.strictEqual(res.action, "noop");
    assert.strictEqual(synced, false);
  }

  console.log("All trakt-mobile-resume tests passed!");
}

await runTests();
