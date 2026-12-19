#!/usr/bin/env node

import { createHash, createPublicKey, verify } from "node:crypto";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

function decode64(value) {
  if (typeof value !== "string" || !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/.test(value))
    throw new Error("invalid base64");
  return Buffer.from(value, "base64");
}

function minisignPublicKey(pubkey) {
  const lines = decode64(pubkey.trim()).toString("utf8").trim().split(/\r?\n/);
  if (lines.length < 2) throw new Error("invalid public key format");
  const raw = decode64(lines[1]);
  if (raw.length !== 42) throw new Error("public key payload must be 42 bytes");
  return { alg: raw.subarray(0, 2).toString(), keyId: raw.subarray(2, 10), pk: raw.subarray(10) };
}

export function verifyUpdaterSignature({ pubkey, data, signature }) {
  try {
    const publicKey = minisignPublicKey(pubkey);
    const lines = decode64(signature.trim()).toString("utf8").trimEnd().split(/\r?\n/);
    if (lines.length < 4) throw new Error("invalid signature format");
    const sigData = decode64(lines[1]);
    if (sigData.length !== 74) throw new Error("signature payload must be 74 bytes");
    const alg = sigData.subarray(0, 2).toString();
    if (!sigData.subarray(2, 10).equals(publicKey.keyId)) return { ok: false, reason: "key ID mismatch" };
    if (!lines[2].startsWith("trusted comment: ")) throw new Error("invalid trusted comment");
    const signatureBytes = sigData.subarray(10);
    const key = createPublicKey({
      key: { kty: "OKP", crv: "Ed25519", x: publicKey.pk.toString("base64url") },
      format: "jwk",
    });
    let payload;
    if (alg === "ED") payload = createHash("blake2b512").update(data).digest();
    else if (alg === "Ed") payload = data;
    else return { ok: false, reason: `unsupported signature algorithm: ${alg}` };
    if (!verify(null, payload, key, signatureBytes))
      return { ok: false, reason: "artifact signature verification failed" };
    const globalSignature = decode64(lines[3]);
    if (globalSignature.length !== 64) throw new Error("global signature must be 64 bytes");
    const trustedComment = Buffer.from(lines[2].slice("trusted comment: ".length));
    if (!verify(null, Buffer.concat([signatureBytes, trustedComment]), key, globalSignature)) {
      return { ok: false, reason: "trusted comment signature verification failed" };
    }
    return { ok: true };
  } catch (error) {
    return { ok: false, reason: error instanceof Error ? error.message : String(error) };
  }
}

function getOption(args, name, optional = false) {
  const i = args.indexOf(name);
  if (i < 0) {
    if (optional) return undefined;
    throw new Error(`missing ${name}`);
  }
  if (!args[i + 1] || args[i + 1].startsWith("--")) throw new Error(`${name} requires a value`);
  return args[i + 1];
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    const args = process.argv.slice(2);
    const configPath = getOption(args, "--config");
    const keyFile = getOption(args, "--pubkey-file", true);
    const config = JSON.parse(await readFile(configPath, "utf8"));
    const pubkey = config.plugins?.updater?.pubkey;
    if (typeof pubkey !== "string") throw new Error("config plugins.updater.pubkey is missing");
    if (keyFile && (await readFile(keyFile, "utf8")).trim() !== pubkey)
      throw new Error(`${keyFile}: public key does not match config`);
    const artifacts = args.filter(
      (arg, i) =>
        !["--config", "--pubkey-file"].includes(arg) && args[i - 1] !== "--config" && args[i - 1] !== "--pubkey-file",
    );
    if (!artifacts.length) throw new Error("at least one artifact is required");
    let failed = false;
    for (const artifact of artifacts) {
      let result;
      try {
        const [data, signature] = await Promise.all([readFile(artifact), readFile(`${artifact}.sig`, "utf8")]);
        result = verifyUpdaterSignature({ pubkey, data, signature });
      } catch (error) {
        result = { ok: false, reason: error instanceof Error ? error.message : String(error) };
      }
      if (!result.ok) {
        console.error(`${path.basename(artifact)}: ${result.reason}`);
        failed = true;
      }
    }
    if (failed) process.exitCode = 1;
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
