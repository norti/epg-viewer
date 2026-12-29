/**
 * Platform-aware file export/import helpers (Android SAF vs Desktop Blob/input).
 */
export async function saveExportedText({
  isAndroidPlatform,
  fileName,
  mimeType,
  content,
  safSave,
  desktopDownload,
}) {
  if (isAndroidPlatform) {
    const res = await safSave?.(fileName, mimeType, content);
    return {
      saved: !!res?.saved,
      cancelled: !!res?.cancelled,
    };
  }
  desktopDownload?.(fileName, mimeType, content);
  return {
    saved: true,
    cancelled: false,
  };
}

export async function readImportedText({ safRead, mimeTypes = [] }) {
  const res = await safRead?.(mimeTypes);
  if (!res || res.cancelled || typeof res.content !== "string") {
    return { cancelled: true };
  }
  return {
    cancelled: false,
    content: res.content,
    name: res.name || "",
  };
}

export function base64ToUint8Array(b64) {
  const clean = String(b64 || "").replace(/\s+/g, "");
  const binStr = atob(clean);
  const len = binStr.length;
  const out = new Uint8Array(len);
  for (let i = 0; i < len; i++) {
    out[i] = binStr.charCodeAt(i);
  }
  return out;
}

export function uint8ArrayToBase64(bytes) {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  const CHUNK = 0x8000;
  let bin = "";
  for (let i = 0; i < u8.length; i += CHUNK) {
    const sub = u8.subarray(i, Math.min(i + CHUNK, u8.length));
    bin += String.fromCharCode(...sub);
  }
  return btoa(bin);
}

export async function saveExportedBinary({
  isAndroidPlatform,
  fileName,
  mimeType,
  dataB64,
  safSaveBinary,
  desktopDownloadBinary,
}) {
  if (isAndroidPlatform) {
    const res = await safSaveBinary?.(fileName, mimeType, dataB64);
    return {
      saved: !!res?.saved,
      cancelled: !!res?.cancelled,
    };
  }
  desktopDownloadBinary?.(fileName, mimeType, base64ToUint8Array(dataB64));
  return {
    saved: true,
    cancelled: false,
  };
}

export async function readImportedBinary({ safReadBinary, mimeTypes = [] }) {
  const res = await safReadBinary?.(mimeTypes);
  if (!res || res.cancelled || typeof res.dataB64 !== "string") {
    return { cancelled: true };
  }
  return {
    cancelled: false,
    dataB64: res.dataB64,
    name: res.name || "",
  };
}

function isProtectedSettingKey(key) {
  return (
    key === "tmdb_api_key" ||
    key.startsWith("trakt_secure_") ||
    key.startsWith("tmdb_secure_") ||
    key.startsWith("google_secure_") ||
    key.startsWith("lng_hash_") ||
    key.startsWith("migration_") ||
    key.startsWith("update_")
  );
}

export function summarizeSettingsBackup(backup) {
  const b = backup && typeof backup === "object" ? backup : {};
  const sources = Array.isArray(b.sources) ? b.sources : [];
  const favorites = Array.isArray(b.favorites) ? b.favorites : [];
  const cusList = Array.isArray(b.channelUserSettings)
    ? b.channelUserSettings
    : [];
  const orders = Array.isArray(b.channelOrders) ? b.channelOrders : [];
  const presets = Array.isArray(b.channelSortPresets)
    ? b.channelSortPresets
    : [];
  const settingsObj =
    b.settings && typeof b.settings === "object" ? b.settings : {};

  const channelDataKeys = new Set();
  let logoUrlsCount = 0;
  let favoriteChannelsCount = 0;

  for (const cus of cusList) {
    if (!cus || typeof cus !== "object") continue;
    const srcId = String(cus.sourceId || "");
    const chId = String(cus.channelId || "");
    const hasCustomName =
      typeof cus.customName === "string" && cus.customName.trim().length > 0;
    if (cus.isHidden || hasCustomName) {
      channelDataKeys.add(`${srcId}::${chId}`);
    }
    if (typeof cus.customIcon === "string" && cus.customIcon.trim().length > 0) {
      logoUrlsCount++;
    }
    if (cus.isFavorite) {
      favoriteChannelsCount++;
    }
  }

  for (const co of orders) {
    if (!co || typeof co !== "object") continue;
    if (co.sourceId && co.sourceId !== "__ALL_FAVORITES__") {
      channelDataKeys.add(`${co.sourceId}::${co.channelId || ""}`);
    }
  }

  const appSettingsCount = Object.keys(settingsObj).filter(
    (k) => !isProtectedSettingKey(k),
  ).length;

  return {
    sourcesCount: sources.length,
    channelDataCount: channelDataKeys.size + presets.length,
    logoUrlsCount,
    favoriteChannelsCount,
    favoriteProgrammesCount: favorites.length,
    appSettingsCount,
    presetsCount: presets.length,
    exportedAt: typeof b.exportedAt === "string" ? b.exportedAt : "",
  };
}

export function summarizeChannelDataImport(channels) {
  const list = Array.isArray(channels) ? channels : [];
  const channelDataKeys = new Set();
  let logoUrlsCount = 0;
  let favoriteChannelsCount = 0;

  for (const ch of list) {
    if (!ch || typeof ch !== "object") continue;
    const srcId = String(ch.sourceId || "");
    const chId = String(ch.channelId || "");
    const hasCustomName =
      typeof ch.customName === "string" && ch.customName.trim().length > 0;
    const hasPos = ch.position !== null && ch.position !== undefined;
    if (ch.isHidden || hasCustomName || hasPos) {
      channelDataKeys.add(`${srcId}::${chId}`);
    }
    if (typeof ch.customIcon === "string" && ch.customIcon.trim().length > 0) {
      logoUrlsCount++;
    }
    if (ch.isFavorite) {
      favoriteChannelsCount++;
    }
  }

  return {
    sourcesCount: 0,
    channelDataCount: channelDataKeys.size,
    logoUrlsCount,
    favoriteChannelsCount,
    favoriteProgrammesCount: 0,
    appSettingsCount: 0,
    presetsCount: 0,
  };
}

export function escapeCsvField(val) {
  if (val === null || val === undefined) return "";
  let str = String(val);
  if (/^[=+\-@\t\r]/.test(str)) {
    str = `'${str}`;
  }
  if (
    str.includes(",") ||
    str.includes('"') ||
    str.includes("\n") ||
    str.includes("\r") ||
    str.includes(";")
  ) {
    return `"${str.replace(/"/g, '""')}"`;
  }
  return str;
}

export function unescapeCsvFormula(val) {
  if (val === null || val === undefined) return "";
  const str = String(val);
  if (/^'[=+\-@\t\r]/.test(str)) {
    return str.slice(1);
  }
  return str;
}

export function maskSourceUrl(rawUrl) {
  const str = String(rawUrl || "").trim();
  if (!str) return "";
  try {
    const parsed = new URL(str);
    const hasUser = Boolean(parsed.username || parsed.password);
    const authPart = hasUser ? "•••:•••@" : "";
    const pathParts = parsed.pathname.split("/").filter(Boolean);
    const maskedPath =
      pathParts.length > 1
        ? `/${pathParts[0]}/•••`
        : parsed.pathname && parsed.pathname !== "/"
          ? parsed.pathname
          : "";
    const maskedQuery = parsed.search ? "?•••" : "";
    return `${parsed.protocol}//${authPart}${parsed.host}${maskedPath}${maskedQuery}`;
  } catch (_) {
    if (str.length <= 16) return "••••••••";
    return `${str.slice(0, 12)}•••${str.slice(-4)}`;
  }
}
