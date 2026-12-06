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
