#!/usr/bin/env node

import { readdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { pathToFileURL } from "node:url";

const RULES = [
  { suffix: "_aarch64.app.tar.gz", target: "darwin", arch: "aarch64", kind: "app_tar_gz", updater: true },
  { suffix: "_x64-setup.exe", target: "windows", arch: "x86_64", kind: "nsis", updater: true },
  { suffix: "_amd64.AppImage", target: "linux", arch: "x86_64", kind: "appimage", updater: true },
  { suffix: ".dmg", target: "darwin", arch: "aarch64", kind: "dmg", updater: false },
];

export async function makeArtifacts({ dir, app, version, require: required = [] }) {
  const names = await readdir(dir);
  const artifacts = [];
  for (const file of names) {
    const rule = RULES.find(({ suffix }) => file.toLowerCase().endsWith(suffix.toLowerCase()));
    if (!rule) continue;
    if (rule.target !== "darwin" && !file.includes(`_${version}_`)) {
      throw new Error(`${file}: filename does not contain version ${version}`);
    }
    const artifact = { file, target: rule.target, arch: rule.arch, kind: rule.kind, updater: rule.updater };
    if (rule.updater) {
      const sigFile = `${file}.sig`;
      let signature;
      try {
        signature = await readFile(path.join(dir, sigFile));
      } catch {
        throw new Error(`${file}: missing ${sigFile}`);
      }
      if (!signature.length) throw new Error(`${file}: empty ${sigFile}`);
      artifact.sig_file = sigFile;
    }
    artifacts.push(artifact);
  }
  const keys = new Set();
  for (const item of artifacts) {
    const key = `${item.target}/${item.arch}/${item.kind}`;
    if (keys.has(key)) throw new Error(`duplicate artifact: ${key}`);
    keys.add(key);
  }
  if (!artifacts.length) throw new Error("no recognized artifacts found");
  for (const key of required) if (!keys.has(key)) throw new Error(`required artifact missing: ${key}`);
  artifacts.sort((a, b) => [a.target, a.arch, a.kind].join("/").localeCompare([b.target, b.arch, b.kind].join("/")));
  return { app, version, artifacts };
}

function option(args, name, { optional = false } = {}) {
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
    const dir = option(args, "--dir");
    const app = option(args, "--app");
    const version = option(args, "--version");
    const out = option(args, "--out");
    if (!/^\d+\.\d+\.\d+(?:-beta\.\d+)?$/.test(version)) throw new Error("version must match X.Y.Z or X.Y.Z-beta.N");
    if (!/^[a-z][a-z0-9-]{1,31}$/.test(app)) throw new Error("app must match ^[a-z][a-z0-9-]{1,31}$");
    const required = option(args, "--require", { optional: true });
    const result = await makeArtifacts({ dir, app, version, require: required ? required.split(",") : [] });
    await writeFile(out, `${JSON.stringify(result, null, 2)}\n`);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  }
}
