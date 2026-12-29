import assert from "node:assert";
import {
  saveExportedText,
  readImportedText,
  saveExportedBinary,
  readImportedBinary,
  base64ToUint8Array,
  uint8ArrayToBase64,
  summarizeSettingsBackup,
  summarizeChannelDataImport,
  escapeCsvField,
  unescapeCsvFormula,
  maskSourceUrl,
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

  // 4. summarizeSettingsBackup & summarizeChannelDataImport compute exact counts
  {
    const summary = summarizeSettingsBackup({
      exportedAt: "2026-12-08 10:00:00",
      sources: [{ id: "s1" }, { id: "s2" }],
      favorites: ["Show A", "Show B"],
      channelUserSettings: [
        { sourceId: "s1", channelId: "c1", isFavorite: true, isHidden: false, customIcon: "https://a/1.png", customName: "Custom 1" },
        { sourceId: "s1", channelId: "c2", isFavorite: false, isHidden: true, customIcon: "  ", customName: null },
      ],
      channelOrders: [
        { sourceId: "s1", channelId: "c1", position: 0 },
        { sourceId: "s1", channelId: "c3", position: 1 },
        { sourceId: "__ALL_FAVORITES__", channelId: "s1::c1", position: 0 },
      ],
      channelSortPresets: [{ id: 1, name: "P1" }],
      settings: { language: "hungarian", tmdb_secure_key: "hidden", update_last_checked: "1" },
    });
    assert.deepStrictEqual(summary, {
      sourcesCount: 2,
      channelDataCount: 4, // c1, c2, c3 + 1 preset (excludes __ALL_FAVORITES__)
      logoUrlsCount: 1,
      favoriteChannelsCount: 1,
      favoriteProgrammesCount: 2,
      appSettingsCount: 1, // excludes tmdb_secure_key & update_last_checked
      presetsCount: 1,
      exportedAt: "2026-12-08 10:00:00",
    });

    const csvSummary = summarizeChannelDataImport([
      { sourceId: "s1", channelId: "c1", isFavorite: 1, isHidden: 0, position: 0, customIcon: "https://a/1.png", customName: null },
      { sourceId: "s1", channelId: "c2", isFavorite: 0, isHidden: 1, position: null, customIcon: null, customName: "Two" },
    ]);
    assert.strictEqual(csvSummary.channelDataCount, 2);
    assert.strictEqual(csvSummary.logoUrlsCount, 1);
    assert.strictEqual(csvSummary.favoriteChannelsCount, 1);
  }

  // 5. CSV formula injection escape + round-trip unescape (+4 channel name preserved!)
  {
    assert.strictEqual(escapeCsvField("=CMD|' /C calc'!A0"), "'=CMD|' /C calc'!A0");
    assert.strictEqual(escapeCsvField("+4"), "'+4");
    assert.strictEqual(escapeCsvField("-1"), "'-1");
    assert.strictEqual(escapeCsvField("@SUM(A1:A2)"), "'@SUM(A1:A2)");
    assert.strictEqual(escapeCsvField("M1 HD"), "M1 HD");

    // Round-trip restores +4 and formula-prefixed names cleanly
    assert.strictEqual(unescapeCsvFormula("'+4"), "+4");
    assert.strictEqual(unescapeCsvFormula("'-1"), "-1");
    assert.strictEqual(unescapeCsvFormula("'=CMD"), "=CMD");
    assert.strictEqual(unescapeCsvFormula("'@SUM"), "@SUM");
    assert.strictEqual(unescapeCsvFormula("'normal"), "'normal");

    // Source URL masking hides credentials & query tokens
    const masked = maskSourceUrl("https://user:secret@iptv.example.com/xmltv/epg.xml?token=xyz123");
    assert.ok(!masked.includes("secret"));
    assert.ok(!masked.includes("xyz123"));
    assert.ok(masked.includes("iptv.example.com"));
  }

  // 6. Binary base64 round-trip and save/read helpers
  {
    const sample = new Uint8Array([0x50, 0x4b, 0x03, 0x04, 0, 255, 42]);
    const b64 = uint8ArrayToBase64(sample);
    assert.deepStrictEqual(base64ToUint8Array(b64), sample);

    let savedBytes = null;
    const deskBin = await saveExportedBinary({
      isAndroidPlatform: false,
      fileName: "settings.zip",
      mimeType: "application/zip",
      dataB64: b64,
      desktopDownloadBinary: (_f, _m, bytes) => {
        savedBytes = bytes;
      },
    });
    assert.deepStrictEqual(deskBin, { saved: true, cancelled: false });
    assert.deepStrictEqual(savedBytes, sample);

    const readBin = await readImportedBinary({
      safReadBinary: async () => ({ cancelled: false, dataB64: b64, name: "settings.zip" }),
      mimeTypes: ["application/zip"],
    });
    assert.deepStrictEqual(readBin, { cancelled: false, dataB64: b64, name: "settings.zip" });
  }

  console.log("All settings-io-helper tests passed!");
}

await runTests();
