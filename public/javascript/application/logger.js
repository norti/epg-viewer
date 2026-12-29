import { invoke, hasTauri } from "./state.js";

let loggerInstalled = false;
let inLogger = false;
let recentMessages = new Map();
const DEDUP_WINDOW_MS = 5000;

function formatArg(arg) {
  if (arg instanceof Error) {
    return `${arg.name}: ${arg.message}`;
  }
  if (typeof arg === "string") return arg;
  try {
    return JSON.stringify(arg);
  } catch (_) {
    return String(arg);
  }
}

function sendLog(level, source, message) {
  if (inLogger || !hasTauri()) return;
  const text = String(message || "").trim();
  if (!text) return;

  const now = Date.now();
  const key = `${level}|${source}|${text.slice(0, 120)}`;
  const prev = recentMessages.get(key) || 0;
  if (now - prev < DEDUP_WINDOW_MS) return;
  recentMessages.set(key, now);
  if (recentMessages.size > 100) {
    for (const [k, ts] of recentMessages.entries()) {
      if (now - ts > DEDUP_WINDOW_MS) recentMessages.delete(k);
    }
  }

  inLogger = true;
  try {
    invoke("log_frontend_event", {
      level,
      source,
      message: text.slice(0, 1800),
    }).catch(() => {});
  } finally {
    inLogger = false;
  }
}

export function initFrontendLogger() {
  if (loggerInstalled || typeof window === "undefined") return;
  loggerInstalled = true;

  window.addEventListener("error", (event) => {
    const loc = event.filename
      ? `${event.filename.split("/").pop()}:${event.lineno || 0}`
      : "window";
    sendLog("ERROR", `js:${loc}`, event.message || String(event.error || "Unknown error"));
  });

  window.addEventListener("unhandledrejection", (event) => {
    sendLog("ERROR", "js:promise", formatArg(event.reason || "Unhandled rejection"));
  });

  const origError = console.error.bind(console);
  console.error = (...args) => {
    origError(...args);
    sendLog("ERROR", "console", args.map(formatArg).join(" "));
  };
}
