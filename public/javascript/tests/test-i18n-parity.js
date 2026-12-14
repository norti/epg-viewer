import assert from "node:assert";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, "..", "..", "..");

function readUtf8NoBom(filePath) {
  const buf = fs.readFileSync(filePath);
  assert.ok(
    !(buf.length >= 3 && buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf),
    `Unexpected UTF-8 BOM in ${filePath}`,
  );
  return buf.toString("utf8");
}

function collectJsFiles(dir) {
  const out = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "tests") continue;
      out.push(...collectJsFiles(full));
    } else if (entry.isFile() && entry.name.endsWith(".js")) {
      out.push(full);
    }
  }
  return out;
}

const enPath = path.join(repoRoot, "public", "languages", "english.lng");
const huPath = path.join(repoRoot, "public", "languages", "hungarian.lng");

const enDict = JSON.parse(readUtf8NoBom(enPath));
const huDict = JSON.parse(readUtf8NoBom(huPath));

const enKeys = new Set(Object.keys(enDict));
const huKeys = new Set(Object.keys(huDict));

const missingInHu = [...enKeys].filter((k) => !huKeys.has(k));
const missingInEn = [...huKeys].filter((k) => !enKeys.has(k));

assert.deepStrictEqual(missingInHu, [], `Keys missing in hungarian.lng: ${missingInHu.join(", ")}`);
assert.deepStrictEqual(missingInEn, [], `Keys missing in english.lng: ${missingInEn.join(", ")}`);

for (const [lang, dict] of [
  ["english.lng", enDict],
  ["hungarian.lng", huDict],
]) {
  for (const [key, val] of Object.entries(dict)) {
    if (Array.isArray(val)) {
      assert.ok(val.length > 0, `${lang}: array key "${key}" must not be empty`);
      for (const item of val) {
        assert.strictEqual(typeof item, "string", `${lang}: "${key}" array item must be string`);
        assert.ok(item.trim().length > 0, `${lang}: "${key}" array item must not be blank`);
      }
    } else {
      assert.strictEqual(typeof val, "string", `${lang}: "${key}" must be string or string[]`);
      assert.ok(val.trim().length > 0, `${lang}: "${key}" must not be blank`);
    }
  }
}

const referencedKeys = new Set();

const htmlPath = path.join(repoRoot, "public", "index.html");
const html = readUtf8NoBom(htmlPath);
const htmlAttrRe = /data-i18n(?:-[a-z-]+)?="([a-zA-Z0-9_]+)"/g;
for (const match of html.matchAll(htmlAttrRe)) {
  referencedKeys.add(match[1]);
}

const jsRoot = path.join(repoRoot, "public", "javascript");
const jsCallRe = /(?:^|[^\w$.])t\(\s*["']([a-zA-Z0-9_]+)["']/gm;
for (const filePath of collectJsFiles(jsRoot)) {
  const src = readUtf8NoBom(filePath);
  for (const match of src.matchAll(jsCallRe)) {
    referencedKeys.add(match[1]);
  }
}

const missingReferenced = [...referencedKeys].filter((k) => !enKeys.has(k) || !huKeys.has(k));
assert.deepStrictEqual(
  missingReferenced,
  [],
  `Referenced i18n keys missing from dictionaries: ${missingReferenced.join(", ")}`,
);

console.log(`All i18n parity checks passed (${enKeys.size} keys, ${referencedKeys.size} static references).`);
