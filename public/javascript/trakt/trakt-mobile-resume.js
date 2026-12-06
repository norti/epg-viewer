/**
 * Handles Android / background resume checks for Trakt Device Code login and periodic sync.
 */
export function createTraktResumeHandler({
  isVisible,
  hasActiveDeviceFlow,
  isEnabled,
  isLoggedIn,
  checkAuthStatus,
  onLoginSuccess,
  onFocusSync,
}) {
  return async function handleResume() {
    if (!isVisible?.()) {
      return { action: "ignored" };
    }

    if (hasActiveDeviceFlow?.()) {
      try {
        const st = await checkAuthStatus?.();
        if (st && st.loggedIn) {
          await onLoginSuccess?.(st.profile || null);
          return { action: "login_completed" };
        }
      } catch (_) {}
      return { action: "login_polled" };
    }

    if (isEnabled?.() && isLoggedIn?.()) {
      try {
        await onFocusSync?.();
      } catch (_) {}
      return { action: "focus_sync" };
    }

    return { action: "noop" };
  };
}
