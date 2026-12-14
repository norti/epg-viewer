import assert from "node:assert";
import { parseEPGDate } from "../application/epg.js";

// Invalid strings -> Invalid Date (NaN)
assert.ok(Number.isNaN(parseEPGDate("").getTime()));
assert.ok(Number.isNaN(parseEPGDate("not-a-date").getTime()));
assert.ok(Number.isNaN(parseEPGDate("20260230120000 +0100").getTime())); // Feb 30 invalid
assert.ok(Number.isNaN(parseEPGDate("20261301120000 +0100").getTime())); // Month 13 invalid
assert.ok(Number.isNaN(parseEPGDate("20260101250000 +0100").getTime())); // Hour 25 invalid

// Valid leap day
assert.strictEqual(
  parseEPGDate("20240229120000 +0000").toISOString(),
  "2024-02-29T12:00:00.000Z",
);

// +0100, +01:00, +01, -05, Z timezone formats
assert.strictEqual(
  parseEPGDate("20260615143000 +0200").toISOString(),
  "2026-06-15T12:30:00.000Z",
);
assert.strictEqual(
  parseEPGDate("20260615143000 +02:00").toISOString(),
  "2026-06-15T12:30:00.000Z",
);
assert.strictEqual(
  parseEPGDate("20260615143000 +02").toISOString(),
  "2026-06-15T12:30:00.000Z",
);
assert.strictEqual(
  parseEPGDate("20260615143000 -05").toISOString(),
  "2026-06-15T19:30:00.000Z",
);
assert.strictEqual(
  parseEPGDate("20260615143000 Z").toISOString(),
  "2026-06-15T14:30:00.000Z",
);

console.log("All parseEPGDate tests passed!");
