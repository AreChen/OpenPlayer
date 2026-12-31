import { createHash } from "node:crypto";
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
// Keep package metadata, About and the bundled GNU text consistent.
const license = "GPL-3.0-only";
for (const path of ["Cargo.toml", "tools/windows-mpv-pack/Cargo.toml", "tools/windows-plugin-preview/Cargo.toml", "tools/windows-thumbnail-provider/Cargo.toml", "tools/windows-setup/Cargo.toml"]) {
  if (matchVersion(await readText(path), /^license = "([^"]+)"$/m, path) !== license) {
    fail(`unexpected license in ${path}`);
  }
}
const gpl = (await readText("LICENSE")).replaceAll("\r\n", "\n");
if (createHash("sha256").update(gpl).digest("hex") !== "3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986") {
  fail("LICENSE must match the GNU GPLv3 text");
}
const notice = await readText("NOTICE");
if (!notice.includes(license) || !notice.includes("MIT License") || !notice.includes("OpenPlayer contributors")) {
  fail("NOTICE must retain the OpenPlayer attribution and original MIT notice");
}
const cargoLock = await readText("Cargo.lock");
if (cargoLockPackageVersion(await readText("tools/windows-thumbnail-provider/Cargo.lock"), "openplayer-isolation")
    !== cargoLockPackageVersion(cargoLock, "openplayer-isolation")) {
  fail("the Explorer provider must link the current preview worker protocol");
}

// Keep every visible label in the custom pages translated. NSIS otherwise
// accepts a missing translation, leaving the user with a blank control.
const setupPages = await readText("apps/desktop/scripts/openplayer-setup.nsh");
const setupLabels = await readText("apps/desktop/scripts/openplayer-setup-locale.nsh");
const setupLanguages = ["ENGLISH", "SIMPCHINESE", "TRADCHINESE", "JAPANESE",
  "KOREAN", "SPANISH", "PORTUGUESEBR", "FRENCH", "GERMAN"];
const labels = new Set(Array.from(setupPages.matchAll(/\$\((Setup\w+)\)/g), m => m[1]));
const translated = new Set();
for (const [, label, language] of setupLabels.matchAll(/^LangString (Setup\w+) \$\{LANG_(\w+)\} ".*\S.*"\r?$/gm)) {
  const key = `${language}.${label}`;
  if (translated.has(key)) fail("duplicate installer label " + key);
  translated.add(key);
}
for (const lang of setupLanguages) {
  for (const label of labels) {
    if (!translated.has(`${lang}.${label}`)) fail(`missing installer label ${lang}.${label}`);
  }
}
const macosDmgScript = await readText("apps/desktop/scripts/build-macos-dmg.sh");
const semverPattern = /^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$/;

const members = workspaceToml.match(/^members\s*=\s*\[([^\]]+)\]/m)?.[1];
if (!members) fail("missing Cargo workspace members");
const inherited = [];
for (const [, directory] of members.matchAll(/"([^"]+)"/g)) {
  const manifest = await readText(`${directory}/Cargo.toml`);
  if (!/^license\.workspace\s*=\s*true\s*$/m.test(manifest)) {
    fail("missing workspace license in " + directory);
  }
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
