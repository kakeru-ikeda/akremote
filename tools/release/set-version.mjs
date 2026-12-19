#!/usr/bin/env node

import { readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

function replacePackageVersion(toml, version) {
  const lines = toml.split(/\r?\n/);
  const eol = toml.includes("\r\n") ? "\r\n" : "\n";
  let inPackage = false;
  let replaced = false;
  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim();
    if (trimmed.startsWith("[")) {
      if (inPackage) break;
      inPackage = trimmed === "[package]";
      continue;
    }
    if (inPackage && /^version\s*=\s*"[^"]*"/.test(trimmed)) {
      lines[i] = lines[i].replace(/^(version\s*=\s*)"[^"]*"/, `$1"${version}"`);
      replaced = true;
      break;
    }
  }
  if (!replaced) {
    throw new Error("src-tauri/Cargo.toml: [package] version line not found");
  }
  return lines.join(eol);
}

export async function setVersion({ root, version }) {
  if (typeof version !== "string" || !/^\d+\.\d+\.\d+(?:-beta\.\d+)?$/.test(version)) {
    throw new Error("version must match X.Y.Z or X.Y.Z-beta.N");
  }

  const confPath = path.join(root, "src-tauri/tauri.conf.json");
  const conf = JSON.parse(await readFile(confPath, "utf8"));
  if (typeof conf.version !== "string") {
    throw new Error("src-tauri/tauri.conf.json: version field not found");
  }
  conf.version = version;
  await writeFile(confPath, `${JSON.stringify(conf, null, 2)}\n`);

  const cargoPath = path.join(root, "src-tauri/Cargo.toml");
  const cargoToml = await readFile(cargoPath, "utf8");
  await writeFile(cargoPath, replacePackageVersion(cargoToml, version));
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  try {
    const args = process.argv.slice(2);
    if (args.length !== 2 || args[0] !== "--version") throw new Error("usage: --version <version>");
    await setVersion({ root: fileURLToPath(new URL("../..", import.meta.url)), version: args[1] });
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
