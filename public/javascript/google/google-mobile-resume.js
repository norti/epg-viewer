/**
 * Handles Android / background resume checks for Google Custom Tabs OAuth recovery
 * and periodic Google Calendar tracked-event synchronization.
 */
export function createGoogleResumeHandler({
  isVisible,
  isLoginInProgress,
  isLoggedIn,
  checkAuthStatus,
  onAuthRecovered,
  syncCalendarEvents,
  nowMs = () => Date.now(),
  minSyncIntervalMs = 15 * 60 * 1000,
}) {
  let lastSyncAt = null;

  return async function handleResume() {
    if (!isVisible?.()) {
      return { action: "ignored" };
    }

    if (isLoginInProgress?.()) {
      try {
        const st = await checkAuthStatus?.();
        if (st && st.loggedIn) {
          await onAuthRecovered?.(st);
          return { action: "auth_recovered" };
        }
      } catch (_) {}
      return { action: "login_still_pending" };
    }

    if (isLoggedIn?.()) {
      const now = nowMs();
      if (lastSyncAt === null || now - lastSyncAt >= minSyncIntervalMs) {
        lastSyncAt = now;
        try {
          await syncCalendarEvents?.();
        } catch (_) {}
        return { action: "calendar_synced" };
      }
      return { action: "throttled" };
    }

    return { action: "noop" };
  };
}
