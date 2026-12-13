// Install published 2.0.5 assets in the same isolated test account used for
// package smoke tests. Production binaries do not accept fixture update origins.
import assert from "node:assert/strict";
import { copyFile, mkdir, mkdtemp, rename } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { PackageSmokeHost } from "./package-smoke-host.mjs";
import { generateMedia, packages, run, sha256, writeEvidence } from "./package-smoke-tools.mjs";

const digests = {
  "OpenPlayer_2.0.5_amd64.AppImage": "4299401abae1c33959e4f0c2925c7e35b3ff3176bd3217d065b8206549107c42",
  "OpenPlayer_2.0.5_amd64.deb": "f35c434a112b21a39a0e3d2a31930b1d9710587b32d6a61c026a8993f41f306a",
  "OpenPlayer_2.0.5_arm64.dmg": "4c9c1b80810cc6a8f9df429102b2d7c746abc7a0b83c1c31e88c4f53e91a17b4",
  "OpenPlayer_2.0.5_x64-setup.exe": "73e32ea5111ecaf2a0bdb03c470e41989bd4b92cf573c56638b753f903091fb5",
  "OpenPlayer_2.0.5_x64.dmg": "75c6e09d80cd799e651bee7ea357209174f6c7ea1880f40ac752ddf3585392c0"
};
const [candidateDir, tag, commit, evidenceDir, helper] = process.argv.slice(2);
const build = await packages(resolve(candidateDir), tag);
assert.equal(build.commit, commit);
await mkdir(evidenceDir, { recursive: true });
const evidence = { from: "v2.0.5", tag, commit, packages: [] };
try {
  for (const path of build.files) {
    const directory = await mkdtemp(join(tmpdir(), "openplayer-published-"));
    const name = basename(path).replace(`OpenPlayer_${tag.slice(1)}_`, "OpenPlayer_2.0.5_");
    assert.ok(digests[name], "missing baseline digest");
    const previous = join(directory, name);
    const result = { name, sha256: digests[name], target: basename(path), targetSha256: await sha256(path) };
    evidence.packages.push(result);
    await run("gh", ["release", "download", "v2.0.5", "--repo", "AreChen/OpenPlayer", "--pattern", name, "--dir", directory]);
    assert.equal(await sha256(previous), digests[name], "published asset failed digest verification");
    const media = await generateMedia(directory);
    const host = new PackageSmokeHost(directory, helper);
    delete host.environment.GH_TOKEN;
    try {
      await host.prepare();
      await host.install(previous, "2.0.5");
      await host.play(media.audio, false);
      const history = (await host.readProfile(media.audio)).history;
      const entry = history.find((item) => basename(item.path) === basename(media.audio));
      assert.ok(entry?.position > 0, "published player failed to save history");
      const before = await host.readProfile(media.audio, "seed");
      // The released binary must be able to load the seeded settings too.
      await host.play(media.video, false);
      const original = await host.checksum();
      if (host.packageKind === "dmg") await rename(host.installDirectory, join(directory, "previous.app"));
      await host.install(path, tag.slice(1));
      assert.notEqual(await host.checksum(), original);
      const video = join(directory, "after upgrade.mp4");
      await copyFile(media.video, video);
      await host.play(video, false);
      const after = await host.readProfile(media.audio);
      assert.deepEqual(after.history.find((item) => item.path === entry.path), entry);
      assert.deepEqual(after.settings, before.settings);
      assert.deepEqual(after.favorites, before.favorites);
      assert.deepEqual(after.retained, before.retained);
      result.verified = ["launch", "resume", "settings", "favorites", "folders", "shortcuts", "plugins", "privacy setting"];
    } finally {
      await host.cleanup();
    }
  }
} finally {
  await writeEvidence(join(evidenceDir, "published-upgrade.json"), evidence);
}
