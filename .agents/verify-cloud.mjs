import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const skipRust = process.argv.includes("--skip-rust");
const skipEslint = process.argv.includes("--skip-eslint");
const repoRoot = path.resolve(import.meta.dirname, "..");

const CHECK_EXTENSIONS = new Set([
  ".rs",
  ".js",
  ".mjs",
  ".css",
  ".html",
  ".lng",
  ".json",
  ".md",
  ".kt",
  ".ps1",
]);

const SCAN_DIRS = [
  "public",
  path.join("src-tauri", "src"),
  path.join("src-tauri", "plugins"),
  ".agents",
];

const EXCLUDED_DIRS = new Set(["target", "node_modules"]);

const ROOT_FILES = [
  "README.md",
  "README.hu.md",
  "PRIVACY_POLICY.md",
  "CHANGELOG.md",
  "CHANGELOG.json",
  "AGENTS.md",
  "eslint.config.mjs",
];

function hasUtf8Bom(filePath) {
  const fd = fs.openSync(filePath, "r");
  try {
    const buf = Buffer.alloc(3);
    const bytesRead = fs.readSync(fd, buf, 0, 3, 0);
    return bytesRead >= 3 && buf[0] === 0xef && buf[1] === 0xbb && buf[2] === 0xbf;
  } finally {
    fs.closeSync(fd);
  }
}

function collectFiles(dirPath, results) {
  if (!fs.existsSync(dirPath)) return;
  for (const entry of fs.readdirSync(dirPath, { withFileTypes: true })) {
    const fullPath = path.join(dirPath, entry.name);
    if (entry.isDirectory()) {
      if (EXCLUDED_DIRS.has(entry.name)) continue;
      collectFiles(fullPath, results);
    } else if (entry.isFile()) {
      if (CHECK_EXTENSIONS.has(path.extname(entry.name).toLowerCase())) {
        results.push(fullPath);
      }
    }
  }
}

function runCommand(cmd, args, options = {}) {
  const result = spawnSync(cmd, args, {
    cwd: repoRoot,
    stdio: "inherit",
    shell: process.platform === "win32",
    ...options,
  });
  if (result.error) {
    throw result.error;
  }
  if (result.status !== 0) {
    throw new Error(`Command failed (${result.status}): ${cmd} ${args.join(" ")}`);
  }
}

function commandExists(cmd, args = ["--version"]) {
  const result = spawnSync(cmd, args, {
    cwd: repoRoot,
    stdio: "ignore",
    shell: process.platform === "win32",
  });
  return !result.error && result.status === 0;
}

console.log("=== 1. UTF-8 (No BOM) check ===");
const filesToCheck = [];
for (const dir of SCAN_DIRS) {
  collectFiles(path.join(repoRoot, dir), filesToCheck);
}
for (const rel of ROOT_FILES) {
  const full = path.join(repoRoot, rel);
  if (fs.existsSync(full) && fs.statSync(full).isFile()) {
    filesToCheck.push(full);
  }
}

const bomErrors = filesToCheck.filter(hasUtf8Bom);
if (bomErrors.length > 0) {
  console.error("UTF-8 BOM detected in:\n" + bomErrors.map((f) => `  - ${path.relative(repoRoot, f)}`).join("\n"));
  process.exit(1);
}
console.log(`UTF-8 (No BOM) OK (${filesToCheck.length} files checked).`);

console.log("=== 2. Node.js tests (including i18n parity) ===");
const testsDir = path.join(repoRoot, "public", "javascript", "tests");
const testFiles = fs
  .readdirSync(testsDir)
  .filter((name) => name.startsWith("test-") && name.endsWith(".js"))
  .sort();

for (const name of testFiles) {
  console.log(`  -> ${name}`);
  runCommand(process.execPath, [path.join(testsDir, name)], { shell: false });
}

console.log("=== 3. ESLint ===");
if (skipEslint) {
  console.log("Skipped (--skip-eslint flag provided).");
} else if (!commandExists("eslint", ["--version"])) {
  console.error("ESLint not found on PATH. Install it globally with: npm install -g eslint");
  process.exit(1);
} else {
  runCommand("eslint", ["public/javascript"]);
}

console.log("=== 4. Optional Rust check (cargo test) ===");
if (skipRust) {
  console.log("Skipped (--skip-rust flag provided). Desktop scripts/verify.ps1 covers full Rust/Windows/Android checks.");
} else {
  const hasCargo = commandExists("cargo", ["--version"]);
  const canRunRust =
    hasCargo &&
    (process.platform === "win32" ||
      (process.platform === "linux" && commandExists("pkg-config", ["--exists", "webkit2gtk-4.1"])));

  if (!canRunRust) {
    console.log(
      "Skipped: fast cloud mode skips native GTK/WebKit Rust compilation when cargo or webkit2gtk-4.1 is unavailable. Run scripts/verify.ps1 on desktop for full Rust/Windows/Android checks."
    );
  } else {
    runCommand("cargo", ["test", "--manifest-path", path.join("src-tauri", "Cargo.toml")]);
  }
}

console.log("\nAll cloud verification gates passed!");
