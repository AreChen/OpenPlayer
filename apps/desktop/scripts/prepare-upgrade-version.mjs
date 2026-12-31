import { execFileSync } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";

const [tag] = process.argv.slice(2);
if (!/^v[234]\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(tag ?? "")) {
  throw new Error("Expected a stable OpenPlayer 2.x, 3.x or 4.x fixture tag");
}
const source = tag.slice(1);
const [major, minor, patch] = source.split(".");
const target = `${major}.${minor}.${BigInt(patch) + 1n}`;
const root = new URL("../../../", import.meta.url);

async function update(path, rewrite) {
  const file = new URL(path, root);
  const previous = await readFile(file, "utf8");
  const next = rewrite(previous);
  if (previous === next) throw new Error(`Fixture version did not change in ${path}`);
  await writeFile(file, next);
}

function versionLine(text) {
  const previous = `version = "${source}"`;
  if (!text.includes(previous)) throw new Error(`Expected fixture source version ${source}`);
  return text.replace(previous, `version = "${target}"`);
}

await update("Cargo.toml", versionLine);
// Let Cargo resolve inherited versions while preserving the independently versioned SDK.
// The workflow reads the fixture tag from stdout.
execFileSync("cargo", ["update", "--workspace", "--offline"], {
  cwd: root,
  stdio: ["ignore", "ignore", "inherit"],
});
// The independently built Shell DLL reuses the workspace's sandbox launcher.
execFileSync("cargo", ["update", "--workspace", "--offline"], {
  cwd: new URL("tools/windows-thumbnail-provider/", root),
  stdio: ["ignore", "ignore", "inherit"],
});

await writeFile(new URL(`docs/releases/v${target}.md`, root), `# OpenPlayer ${target}\n\nIsolated update fixture for ${tag}.\n`, { flag: "wx" });
console.log(`v${target}`);
