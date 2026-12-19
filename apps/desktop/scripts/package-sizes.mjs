import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, mkdtempSync, readdirSync, rmSync, rmdirSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const stable = /^v\d+\.\d+\.\d+$/;
const compare = new Intl.Collator("en", { numeric: true }).compare;
const setup = "Windows x64 setup";
const labels = new Map([
  ["x64-setup.exe", setup],
  ["amd64.deb", "Linux x64 deb"],
  ["amd64.AppImage", "Linux x64 AppImage"],
  ["arm64.dmg", "macOS arm64 DMG"],
  ["x64.dmg", "macOS x64 DMG"],
]);

// Compare within the same major version, independent of the GitHub Latest marker.
export function previousRelease(tag, releases) {
  return releases.filter(r => !r.draft && !r.prerelease && stable.test(r.tag_name)
    && r.tag_name.split(".")[0] === tag.split(".")[0] && compare(r.tag_name, tag) < 0)
    .sort((a, b) => compare(b.tag_name, a.tag_name))[0];
}

export function packageSizes(tag, assets) {
  const sizes = new Map();
  const prefix = "OpenPlayer_" + tag.slice(1) + "_";
  for (const { name, size } of assets) {
    if (!name.startsWith(prefix)) continue;
    const suffix = name.slice(prefix.length);
    const label = /^x64-update-[a-f0-9]{64}\.exe$/.test(suffix) ? "Windows x64 OTA" : labels.get(suffix);
    if (label && Number.isSafeInteger(size) && size > 0) sizes.set(label, size);
  }
  return sizes;
}

export function packedSizes(listing) {
  const blocks = new Map([
    ["openplayer-desktop.exe", "Player (packed)"],
    ["openplayer-mcp.exe", "MCP (packed)"],
    ["openplayer-mcp.new", "MCP (packed)"],
    ["libmpv-2.dll.zst", "libmpv (packed)"],
    ["libmpv-2.dll", "libmpv (packed)"],
  ]);
  const sizes = new Map();
  for (const entry of listing.split(/\r?\n\r?\n/)) {
    const name = /^Path = (.+)$/m.exec(entry)?.[1].split(/[\\/]/).pop();
    const size = Number(/^Packed Size = (\d+)$/m.exec(entry)?.[1]);
    if (blocks.has(name) && size > 0) sizes.set(blocks.get(name), size);
    if (/^openplayer_thumbnail-[0-9a-f]{16}\.dll$/i.test(name) && size > 0) {
      sizes.set("Explorer thumbnails (packed)", size);
    }
  }
  return sizes;
}

function addWindowsBlocks(sizes, tag, directory) {
  const installer = join(directory, "OpenPlayer_" + tag.slice(1) + "_x64-setup.exe");
  if (statSync(installer).size !== sizes.get(setup)) throw new Error("Unexpected setup size");
  const windows7z = join(process.env.ProgramFiles ?? "C:/Program Files", "7-Zip", "7z.exe");
  const listing = execFileSync(existsSync(windows7z) ? windows7z : "7z",
    ["l", "-slt", "-ba", installer], { encoding: "utf8", timeout: 15000 });
  for (const [key, bytes] of packedSizes(listing)) sizes.set(key, bytes);
}

function localSizes(tag, directory) {
  const assets = readdirSync(directory).map(name => ({ name, size: statSync(join(directory, name)).size }));
  const sizes = packageSizes(tag, assets);
  if (sizes.has(setup)) {
    try {
      addWindowsBlocks(sizes, tag, directory);
    } catch {
      console.warn("7-Zip listing unavailable for " + tag);
    }
  }
  return sizes;
}

function githubBaseline(tag, windows) {
  const repo = process.env.GITHUB_REPOSITORY;
  if (!repo) return;
  const releases = execFileSync("gh", ["api", "--paginate", "--slurp", "repos/" + repo + "/releases?per_page=100"],
    { encoding: "utf8", timeout: 15000, maxBuffer: 16 * 1024 ** 2 });
  const previous = previousRelease(tag, JSON.parse(releases).flat());
  if (!previous) return;
  const prior = previous.tag_name;
  const sizes = packageSizes(prior, previous.assets);
  // Metadata covers every download. Only Windows needs to list the NSIS archive.
  if (windows && sizes.has(setup)) {
    const directory = mkdtempSync(join(tmpdir(), "openplayer-size-"));
    const name = "OpenPlayer_" + prior.slice(1) + "_x64-setup.exe";
    try {
      execFileSync("gh", ["release", "download", prior, "--repo", repo, "--pattern", name, "--dir", directory],
        { timeout: 60000 });
      addWindowsBlocks(sizes, prior, directory);
    } catch {
      console.warn("Previous NSIS listing unavailable, keeping release asset sizes");
    } finally {
      rmSync(join(directory, name), { force: true });
      rmdirSync(directory);
    }
  }
  return { tag: prior, sizes };
}

const mib = bytes => (bytes / 1024 ** 2).toFixed(3);

export function summary(tag, sizes, previous) {
  const lines = [
    "## OpenPlayer package sizes · " + tag,
    "",
    "| Item | Candidate (MiB) | " + (previous?.tag ?? "Baseline") + " (MiB) | Change (bytes) |",
    "| --- | ---: | ---: | ---: |",
  ];
  for (const [label, bytes] of sizes) {
    const before = previous?.sizes.get(label);
    const delta = before ? (bytes > before ? "+" : "") + (bytes - before).toLocaleString("en-US") : "—";
    lines.push(["", label, mib(bytes), before ? mib(before) : "—", delta, ""].join(" | ").trim());
  }
  lines.push("");
  if (!previous) lines.push("No earlier stable release was available for comparison.");
  if (sizes.has(setup)) lines.push("Packed rows are components of the full installer. OTA is a separate download.");
  return lines.join("\n") + "\n";
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [tag, directory, baseline, folder = directory] = process.argv.slice(2);
  if (!stable.test(tag) || !directory || (baseline && baseline !== "--github" && !stable.test(baseline))) {
    throw new Error("Use package-sizes.mjs TAG DIRECTORY [--github | BASE_TAG [BASE_DIRECTORY]]");
  }
  const sizes = localSizes(tag, resolve(directory));
  if (!sizes.size) throw new Error("No packages found for " + tag);
  let previous;
  if (baseline === "--github") {
    try {
      previous = githubBaseline(tag, sizes.has(setup));
    } catch {
      console.warn("GitHub baseline unavailable, reporting current package sizes");
    }
  } else if (baseline) {
    previous = { tag: baseline, sizes: localSizes(baseline, resolve(folder)) };
  }
  const report = summary(tag, sizes, previous);
  process.stdout.write(report);
  if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report);
}
