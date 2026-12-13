import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";

const root = new URL("../../../", import.meta.url);

function rootFile(path) {
  return new URL(path, root);
}

function fail(message) {
  throw new Error(`release metadata check failed: ${message}`);
}

async function readText(path) {
  return readFile(rootFile(path), "utf8");
}

function matchVersion(source, pattern, label) {
  const match = pattern.exec(source);
  if (!match) {
    fail(`missing ${label} version`);
  }
  return match[1];
}

function cargoLockPackageVersion(source, packageName) {
  const packageBlocks = source.split(/\r?\n\[\[package\]\]\r?\n/);
  for (const block of packageBlocks) {
    if (new RegExp(`name = "${packageName}"`).test(block)) {
      return matchVersion(block, /^version = "([^"]+)"$/m, `Cargo.lock package ${packageName}`);
    }
  }
  fail(`missing Cargo.lock package ${packageName}`);
}

const workspaceToml = await readText("Cargo.toml");
const cargoLock = await readText("Cargo.lock");
const macosDmgScript = await readText("apps/desktop/scripts/build-macos-dmg.sh");
const semverPattern = /^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/;

const members = workspaceToml.match(/^members\s*=\s*\[([^\]]+)\]/m)?.[1];
if (!members) fail("missing Cargo workspace members");
const inherited = [];
for (const [, directory] of members.matchAll(/"([^"]+)"/g)) {
  const manifest = await readText(`${directory}/Cargo.toml`);
  if (/^version\.workspace\s*=\s*true\s*$/m.test(manifest)) {
    inherited.push(matchVersion(manifest, /^name\s*=\s*"([^"]+)"/m, directory));
  }
}
if (!inherited.includes("openplayer-desktop")) fail("desktop must inherit the workspace version");
const versions = new Map([
  ["Cargo workspace", matchVersion(workspaceToml, /\[workspace\.package\][\s\S]*?^version = "([^"]+)"$/m, "Cargo workspace")],
  ...inherited
    .map((name) => [`Cargo.lock ${name}`, cargoLockPackageVersion(cargoLock, name)]),
]);

const uniqueVersions = new Set(versions.values());
if (uniqueVersions.size !== 1) {
  const details = [...versions.entries()].map(([label, version]) => `${label}: ${version}`).join("\n");
  fail(`version mismatch\n${details}`);
}

const [version] = uniqueVersions;
if (!semverPattern.test(version)) {
  fail(`version is not valid semver: ${version}`);
}

const expectedTag = `v${version}`;
const cliTag = process.argv.find((arg) => arg.startsWith("--tag="))?.slice("--tag=".length);
const releaseTag = cliTag || process.env.RELEASE_TAG || (process.env.GITHUB_REF_TYPE === "tag" ? process.env.GITHUB_REF_NAME : "");
if (releaseTag && releaseTag !== expectedTag) {
  fail(`tag ${releaseTag} does not match package version ${expectedTag}`);
}

const releaseNotesPath = `docs/releases/${expectedTag}.md`;
if (!existsSync(rootFile(releaseNotesPath))) {
  fail(`missing release notes: ${releaseNotesPath}`);
}

if (!/ln -s \/Applications "\$dmg_root\/Applications"/.test(macosDmgScript)) {
  fail("macOS DMG builder must add an Applications symlink for drag-and-drop installation");
}

if (!/hdiutil create[\s\S]*-srcfolder "\$dmg_root"/.test(macosDmgScript)) {
  fail("macOS DMG builder must use the staged DMG folder");
}

console.log(`release metadata ok: ${version}`);
