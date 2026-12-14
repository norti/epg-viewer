import assert from "node:assert";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { SearchUtils } from "../utils/search.js";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const fixturePath = path.resolve(
  __dirname,
  "..",
  "..",
  "..",
  "src-tauri",
  "tests",
  "fixtures",
  "search_and_titles.json",
);

const vectors = JSON.parse(fs.readFileSync(fixturePath, "utf8"));

for (const c of vectors.searchCases) {
  const opts = {};
  if (typeof c.fuzzy === "boolean") opts.fuzzy = c.fuzzy;
  if (typeof c.minFuzzyLength === "number") opts.minFuzzyLength = c.minFuzzyLength;
  const actual = SearchUtils.fuzzyMatch(c.text, c.query, opts);
  assert.strictEqual(
    actual,
    c.expected,
    `Mismatch for text="${c.text}", query="${c.query}", opts=${JSON.stringify(opts)}`,
  );
}

console.log(`All shared JS/Rust vector tests passed (${vectors.searchCases.length} cases).`);
