import { invoke, hasTauri } from "./state.js";

let platformInfo = {
  os: "unknown",
  isAndroid: false,
  isMobile: false,
  appVersion: "",
};

let platformInitialized = false;

export async function initPlatform() {
  if (platformInitialized) return platformInfo;

  let detected = null;
  if (hasTauri()) {
    try {
      detected = await invoke("get_platform_info");
    } catch (_) {
      detected = null;
    }
  }

  if (detected && typeof detected === "object") {
    platformInfo = {
      os: detected.os || "unknown",
      isAndroid: !!detected.isAndroid,
      isMobile: !!detected.isMobile,
      appVersion: detected.appVersion || "",
    };
  } else {
    const uaAndroid =
      typeof navigator !== "undefined" &&
      /Android/i.test(navigator.userAgent || "");
    platformInfo = {
      os: uaAndroid ? "android" : "unknown",
      isAndroid: uaAndroid,
      isMobile: uaAndroid,
      appVersion: "",
    };
  }

  platformInitialized = true;

  if (platformInfo.isAndroid && typeof document !== "undefined") {
    document.documentElement?.classList.add("platform-android");
    document.body?.classList.add("platform-android");
    if (hasTauri()) {
      invoke("plugin:epg-android-bridge|configure_system_bars", {
        payload: { darkBgHex: "#181920" },
      }).catch(() => {});
    }
  }

  return platformInfo;
}

export function isAndroid() {
  return !!platformInfo.isAndroid;
}

export function isMobile() {
  return !!platformInfo.isMobile;
}

export function getPlatformInfo() {
  return { ...platformInfo };
}

export async function openExternalUrl(url) {
  return invoke("open_url", { url });
}

export async function safSaveTextFile(fileName, mimeType, content) {
  return invoke("plugin:epg-android-bridge|saf_save_text_file", {
    payload: { fileName, mimeType, content },
  });
}

export async function safReadTextFile(mimeTypes = []) {
  return invoke("plugin:epg-android-bridge|saf_read_text_file", {
    payload: { mimeTypes },
  });
}

export async function shareTextFile(fileName, mimeType, content) {
  return invoke("plugin:epg-android-bridge|share_text_file", {
    payload: { fileName, mimeType, content },
  });
}

export async function safSaveBinaryFile(fileName, mimeType, dataB64) {
  return invoke("plugin:epg-android-bridge|saf_save_binary_file", {
    payload: { fileName, mimeType, dataB64 },
  });
}

export async function safReadBinaryFile(mimeTypes = []) {
  return invoke("plugin:epg-android-bridge|saf_read_binary_file", {
    payload: { mimeTypes },
  });
}

export async function shareBinaryFile(fileName, mimeType, dataB64) {
  return invoke("plugin:epg-android-bridge|share_binary_file", {
    payload: { fileName, mimeType, dataB64 },
  });
}

let syncWakeLockRefCount = 0;

export async function setSyncWakeLock(enabled) {
  if (!isAndroid()) return { active: false };
  const want = !!enabled;
  if (want) {
    syncWakeLockRefCount++;
    if (syncWakeLockRefCount > 1) {
      return { active: true };
    }
  } else {
    if (syncWakeLockRefCount <= 0) {
      return { active: false };
    }
    syncWakeLockRefCount--;
    if (syncWakeLockRefCount > 0) {
      return { active: true };
    }
  }
  try {
    return await invoke("plugin:epg-android-bridge|set_sync_wake_lock", {
      payload: { enabled: want },
    });
  } catch (_) {
    if (want) {
      syncWakeLockRefCount = Math.max(0, syncWakeLockRefCount - 1);
    }
    return { active: false };
  }
}

export async function moveTaskToBack() {
  if (!isAndroid()) return { ok: false };
  return invoke("plugin:epg-android-bridge|move_task_to_back");
}
