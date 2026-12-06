import assert from "node:assert";
import {
  saveExportedText,
  readImportedText,
} from "../application/settings-io-helper.js";

async function runTests() {
  // 1. Android saveExportedText calls SAF save and reports saved/cancelled
  {
    let received = null;
    const okRes = await saveExportedText({
      isAndroidPlatform: true,
      fileName: "backup.json",
      mimeType: "application/json",
      content: '{"ok":true}',
      safSave: async (fileName, mimeType, content) => {
        received = { fileName, mimeType, content };
        return { saved: true, cancelled: false };
      },
      desktopDownload: () => {
        throw new Error("desktopDownload must not run on Android");
      },
    });
    assert.deepStrictEqual(okRes, { saved: true, cancelled: false });
    assert.deepStrictEqual(received, {
      fileName: "backup.json",
      mimeType: "application/json",
      content: '{"ok":true}',
    });

    const cancelRes = await saveExportedText({
      isAndroidPlatform: true,
      fileName: "backup.json",
      mimeType: "application/json",
      content: "{}",
      safSave: async () => ({ saved: false, cancelled: true }),
    });
    assert.deepStrictEqual(cancelRes, { saved: false, cancelled: true });
  }

  // 2. Desktop saveExportedText calls desktopDownload directly
  {
    let dlArgs = null;
    const deskRes = await saveExportedText({
      isAndroidPlatform: false,
      fileName: "channels.csv",
      mimeType: "text/csv",
      content: "a;b",
      safSave: async () => {
        throw new Error("safSave must not run on desktop");
      },
      desktopDownload: (fileName, mimeType, content) => {
        dlArgs = { fileName, mimeType, content };
      },
    });
    assert.deepStrictEqual(deskRes, { saved: true, cancelled: false });
    assert.deepStrictEqual(dlArgs, {
      fileName: "channels.csv",
      mimeType: "text/csv",
      content: "a;b",
    });
  }

  // 3. readImportedText handles cancelled and valid content
  {
    const cancelled = await readImportedText({
      safRead: async () => ({ cancelled: true, content: null }),
      mimeTypes: ["application/json"],
    });
    assert.deepStrictEqual(cancelled, { cancelled: true });

    const loaded = await readImportedText({
      safRead: async (types) => {
        assert.deepStrictEqual(types, ["text/csv"]);
        return { cancelled: false, content: "h1;h2\n1;2", name: "ch.csv" };
      },
      mimeTypes: ["text/csv"],
    });
    assert.deepStrictEqual(loaded, {
      cancelled: false,
      content: "h1;h2\n1;2",
      name: "ch.csv",
    });
  }

  console.log("All settings-io-helper tests passed!");
}

await runTests();
