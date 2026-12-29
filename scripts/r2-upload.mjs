import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

function loadEnvLocal(envPath) {
  if (!fs.existsSync(envPath)) return;
  const lines = fs.readFileSync(envPath, "utf8").split(/\r?\n/);
  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const eqIdx = line.indexOf("=");
    if (eqIdx <= 0) continue;
    const key = line.slice(0, eqIdx).trim();
    let val = line.slice(eqIdx + 1).trim();
    if (
      (val.startsWith('"') && val.endsWith('"')) ||
      (val.startsWith("'") && val.endsWith("'"))
    ) {
      val = val.slice(1, -1);
    }
    if (!process.env[key]) {
      process.env[key] = val;
    }
  }
}

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg.startsWith("--")) {
      const key = arg.slice(2);
      const next = argv[i + 1];
      if (next !== undefined && !next.startsWith("--")) {
        args[key] = next;
        i++;
      } else {
        args[key] = "true";
      }
    }
  }
  return args;
}

function sha256Hex(data) {
  return crypto.createHash("sha256").update(data).digest("hex");
}

function hmacSha256(key, data) {
  return crypto.createHmac("sha256", key).update(data).digest();
}

function encodeR2Key(key) {
  return key
    .replace(/^\/+/, "")
    .split("/")
    .map((seg) => encodeURIComponent(seg))
    .join("/");
}

async function checkObjectExistsR2({
  endpoint,
  bucket,
  accessKeyId,
  secretAccessKey,
  key,
}) {
  const payloadHash = sha256Hex(Buffer.alloc(0));
  const now = new Date();
  const amzDate = now.toISOString().replace(/[:-]|\.\d{3}/g, "");
  const dateStamp = amzDate.slice(0, 8);
  const region = "auto";
  const service = "s3";

  const baseUrl = new URL(endpoint.replace(/\/+$/, ""));
  const encodedKey = encodeR2Key(key);
  const basePath = baseUrl.pathname === "/" ? "" : baseUrl.pathname.replace(/\/+$/, "");
  const canonicalUri = `${basePath}/${encodeURIComponent(bucket)}/${encodedKey}`;
  const targetUrl = `${baseUrl.origin}${canonicalUri}`;

  const headersToSign = {
    host: baseUrl.host,
    "x-amz-content-sha256": payloadHash,
    "x-amz-date": amzDate,
  };
  const sortedHeaderNames = Object.keys(headersToSign).sort();
  const canonicalHeaders = sortedHeaderNames
    .map((name) => `${name}:${String(headersToSign[name]).trim()}\n`)
    .join("");
  const signedHeaders = sortedHeaderNames.join(";");
  const canonicalRequest = [
    "HEAD",
    canonicalUri,
    "",
    canonicalHeaders,
    signedHeaders,
    payloadHash,
  ].join("\n");
  const credentialScope = `${dateStamp}/${region}/${service}/aws4_request`;
  const stringToSign = [
    "AWS4-HMAC-SHA256",
    amzDate,
    credentialScope,
    sha256Hex(canonicalRequest),
  ].join("\n");
  const kDate = hmacSha256(`AWS4${secretAccessKey}`, dateStamp);
  const kRegion = hmacSha256(kDate, region);
  const kService = hmacSha256(kRegion, service);
  const kSigning = hmacSha256(kService, "aws4_request");
  const signature = crypto
    .createHmac("sha256", kSigning)
    .update(stringToSign)
    .digest("hex");
  const authorization = `AWS4-HMAC-SHA256 Credential=${accessKeyId}/${credentialScope}, SignedHeaders=${signedHeaders}, Signature=${signature}`;

  const requestHeaders = {
    ...headersToSign,
    Authorization: authorization,
  };
  delete requestHeaders.host;

  const response = await fetch(targetUrl, {
    method: "HEAD",
    headers: requestHeaders,
  });
  return response.status === 200;
}

async function uploadToR2({
  endpoint,
  bucket,
  accessKeyId,
  secretAccessKey,
  key,
  filePath,
  contentType,
  cacheControl,
}) {
  const body = fs.readFileSync(filePath);
  const payloadHash = sha256Hex(body);

  const now = new Date();
  const amzDate = now.toISOString().replace(/[:-]|\.\d{3}/g, "");
  const dateStamp = amzDate.slice(0, 8);
  const region = "auto";
  const service = "s3";

  const baseUrl = new URL(endpoint.replace(/\/+$/, ""));
  const encodedKey = encodeR2Key(key);
  const basePath = baseUrl.pathname === "/" ? "" : baseUrl.pathname.replace(/\/+$/, "");
  const canonicalUri = `${basePath}/${encodeURIComponent(bucket)}/${encodedKey}`;
  const targetUrl = `${baseUrl.origin}${canonicalUri}`;

  const headersToSign = {
    host: baseUrl.host,
    "x-amz-content-sha256": payloadHash,
    "x-amz-date": amzDate,
  };
  if (contentType) {
    headersToSign["content-type"] = contentType;
  }
  if (cacheControl) {
    headersToSign["cache-control"] = cacheControl;
  }

  const sortedHeaderNames = Object.keys(headersToSign).sort();
  const canonicalHeaders = sortedHeaderNames
    .map((name) => `${name}:${String(headersToSign[name]).trim()}\n`)
    .join("");
  const signedHeaders = sortedHeaderNames.join(";");

  const canonicalRequest = [
    "PUT",
    canonicalUri,
    "",
    canonicalHeaders,
    signedHeaders,
    payloadHash,
  ].join("\n");

  const credentialScope = `${dateStamp}/${region}/${service}/aws4_request`;
  const stringToSign = [
    "AWS4-HMAC-SHA256",
    amzDate,
    credentialScope,
    sha256Hex(canonicalRequest),
  ].join("\n");

  const kDate = hmacSha256(`AWS4${secretAccessKey}`, dateStamp);
  const kRegion = hmacSha256(kDate, region);
  const kService = hmacSha256(kRegion, service);
  const kSigning = hmacSha256(kService, "aws4_request");
  const signature = crypto
    .createHmac("sha256", kSigning)
    .update(stringToSign)
    .digest("hex");

  const authorization = `AWS4-HMAC-SHA256 Credential=${accessKeyId}/${credentialScope}, SignedHeaders=${signedHeaders}, Signature=${signature}`;

  const requestHeaders = {
    ...headersToSign,
    Authorization: authorization,
  };
  delete requestHeaders.host;

  const response = await fetch(targetUrl, {
    method: "PUT",
    headers: requestHeaders,
    body,
  });

  if (!response.ok) {
    const errText = await response.text().catch(() => "");
    throw new Error(
      `R2 upload failed for "${key}" (HTTP ${response.status}): ${errText}`
    );
  }

  console.log(`[R2] Uploaded ${key} (${body.length} bytes)`);
}

async function main() {
  const repoRoot = path.resolve(import.meta.dirname, "..");
  loadEnvLocal(path.join(repoRoot, ".env.local"));

  const args = parseArgs(process.argv.slice(2));
  const filePath = args.file;
  const key = args.key;
  const defaultContentType =
    typeof filePath === "string" && filePath.toLowerCase().endsWith(".apk")
      ? "application/vnd.android.package-archive"
      : "application/octet-stream";
  const contentType = args["content-type"] || defaultContentType;
  const cacheControl = args["cache-control"] || "";
  const noOverwrite = args["no-overwrite"] === "true" && args["allow-overwrite"] !== "true";

  if (!filePath || !key) {
    console.error(
      "Usage: node scripts/r2-upload.mjs --file <path> --key <r2-key> [--content-type <mime>] [--cache-control <cc>] [--no-overwrite] [--allow-overwrite]"
    );
    process.exit(1);
  }

  const bucket = process.env.R2_BUCKET_NAME;
  const accessKeyId = process.env.R2_ACCESS_KEY_ID;
  const secretAccessKey = process.env.R2_SECRET_ACCESS_KEY;
  const endpoint =
    process.env.R2_ENDPOINT ||
    (process.env.R2_ACCOUNT_ID
      ? `https://${process.env.R2_ACCOUNT_ID}.r2.cloudflarestorage.com`
      : "");

  if (!endpoint || !bucket || !accessKeyId || !secretAccessKey) {
    console.error(
      "Missing R2 configuration. Ensure R2_ENDPOINT (or R2_ACCOUNT_ID), R2_BUCKET_NAME, R2_ACCESS_KEY_ID, and R2_SECRET_ACCESS_KEY are set in .env.local."
    );
    process.exit(1);
  }

  if (noOverwrite) {
    const exists = await checkObjectExistsR2({
      endpoint,
      bucket,
      accessKeyId,
      secretAccessKey,
      key,
    });
    if (exists) {
      throw new Error(
        `R2 object "${key}" already exists (immutable release). Pass --allow-overwrite to replace it.`
      );
    }
  }

  await uploadToR2({
    endpoint,
    bucket,
    accessKeyId,
    secretAccessKey,
    key,
    filePath: path.resolve(filePath),
    contentType,
    cacheControl,
  });
}

main().catch((err) => {
  console.error(err.message || err);
  process.exit(1);
});
