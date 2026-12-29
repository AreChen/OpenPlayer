import assert from "node:assert/strict";
import { copyFile, mkdir, mkdtemp, readFile, rm, stat, utimes, writeFile } from "node:fs/promises";
import { tmpdir, userInfo } from "node:os";
import { basename, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { PackageSmokeHost } from "./package-smoke-host.mjs";
import { generateMedia, packages, run, sha256, start, waitFor, withFixture, writeEvidence } from "./package-smoke-tools.mjs";

const [baseDirectory, targetDirectory, tag, targetTag, commit, evidenceDirectory, profileHelper] = process.argv.slice(2);
if (!profileHelper) {
  throw new Error("Use run-upgrade-smoke.mjs BASE_DIR TARGET_DIR BASE_TAG TARGET_TAG COMMIT EVIDENCE_DIR PROFILE_HELPER");
}
const from = await packages(resolve(baseDirectory), tag);
const to = await packages(resolve(targetDirectory), targetTag);
assert.equal(from.commit, commit);
assert.equal(to.commit, commit);
assert.equal(from.platform, to.platform);
const oldVersion = tag.slice(1);
const newVersion = targetTag.slice(1);

async function processAlive(player) {
  assert.equal(player.child.exitCode, null, "updater unexpectedly exited the original player");
  assert.equal(player.child.signalCode, null, "updater unexpectedly stopped the original player");
}

async function awaitStatus(file, predicate) {
  return waitFor(`status matching the upgrade expectation in ${file}`, async () => {
    const text = await readFile(file, "utf8").catch((error) => {
      if (error.code === "ENOENT") return "";
      throw error;
    });
    return predicate(text);
  }, 150_000);
}

const policyPath = "/etc/polkit-1/rules.d/00-openplayer-package-smoke.rules";

async function polkit(host, allow) {
  const rule = join(host.directory, "polkit-test.rules");
  const user = JSON.stringify(userInfo().username);
  await writeFile(rule, `
polkit.addRule(function(action, subject) {
  if (action.id === "org.freedesktop.policykit.exec"
      && action.lookup("program") === "/usr/bin/apt-get"
      && subject.user === ${user}) {
    return polkit.Result.${allow ? "YES" : "NO"};
  }
});
`);
  await run("sudo", ["install", "-o", "root", "-g", "root", "-m", "644", rule, policyPath]);
  await waitFor("temporary apt-get PolicyKit rule", async () => {
    const result = await start("pkexec", ["--disable-internal-agent", "/usr/bin/apt-get", "--version"], { stdio: "ignore" }).finished;
    return allow ? result.code === 0 : result.code === 126 || result.code === 127;
  }, 15_000);
}

async function attemptUpdate(host, packagePath, mode, media) {
  const file = join(host.directory, `${mode}.status`);
  // Only the original installation expects an offer. After relaunch the same feed is current.
  const waitForUpdate = (predicate) => awaitStatus(file, (text) => {
    assert.doesNotMatch(text, /^current$/m, `Updater reported no offer during ${oldVersion} → ${newVersion} (${file})`);
    return predicate(text);
  });
  let result;
  let downloadedCopy;
  const requests = await withFixture(packagePath, targetTag, mode, async (origin) => {
    let player;
    let window;
    const environment = { OPENPLAYER_TEST_UPDATE_ORIGIN: origin };
    if (process.platform === "win32") {
      const action = mode === "cancel" ? "install" : "install-silent";
      player = host.launch(["--smoke-update", action, file, media], environment);
      window = await host.window(player);
      await waitForUpdate((text) => {
        if (text.includes("error:") && (mode === "install" || mode === "cancel")) throw new Error(text.trim());
        return text.includes(`started:${oldVersion}`) && text.includes("playing");
      });
      if (mode === "cancel") {
        const installer = await waitForUpdate((text) => /^installer:(\d+)$/m.exec(text)?.[1]);
        await host.cancelWindowsInstaller(installer);
        result = await waitForUpdate((text) => text.includes("installer-exit:") && text.trim());
      } else if (mode === "install") {
        await waitForUpdate((text) => /^installer:(\d+)$/m.exec(text)?.[1]);
        await waitFor("NSIS to replace the running OpenPlayer executable", async () => {
          const current = await host.version().catch(() => null);
          const exited = player.child.exitCode !== null || player.child.signalCode !== null;
          return current === newVersion && exited;
        }, 120_000);
        result = (await readFile(file, "utf8")).trim();
        assert.ok(result.includes(`verified:${newVersion}`), "the updater did not verify the NSIS payload");
        return;
      } else {
        result = await waitForUpdate((text) => text.includes("error:") && text.trim());
        assert.ok(!result.includes("installer:"), "installer was invoked on an unusable download");
      }
    } else {
      const install = mode !== "cancel" || host.packageKind === "deb";
      player = host.launch(["--smoke-update", install ? "install" : "verify", file, media], environment);
      window = await host.window(player);
      const complete = mode === "install"
        ? (host.packageKind === "dmg" ? "opened:" : "installed")
        : install ? "error:" : "verified:";
      result = await waitForUpdate((text) => {
        if (mode === "install" && text.includes("error:")) throw new Error(text.trim());
        return text.includes(complete) && text.trim();
      });
      assert.ok(result.includes("started:" + oldVersion) && result.includes("playing"));
      if (mode === "install" || !install) assert.ok(result.includes("verified:" + newVersion));
      if (mode === "install" && host.packageKind === "dmg") {
        downloadedCopy = join(host.directory, basename(packagePath));
        const path = /^opened:(.+)$/m.exec(result)?.[1];
        assert.ok(path, "the updater did not open the verified DMG");
        await copyFile(path, downloadedCopy);
        assert.equal(await sha256(downloadedCopy), await sha256(packagePath));
      }
    }
    await processAlive(player);
    const { code, signal } = await host.close(player, window);
    assert.equal(code, 0, `the original player exited with ${code ?? signal}`);
  });
  const downloads = requests.filter((path) => path.endsWith(`/${basename(packagePath)}`));
  if (mode !== "offline") {
    assert.ok(downloads.length, `the ${mode} test did not reach the actual package request`);
  } else {
    assert.equal(downloads.length, 0, `${mode} must leave the package undownloaded`);
  }
  return { result, requests, downloadedCopy };
}

// The patch fixture upgrades the player without changing the stdio bridge.
// Keep two independent clients connected so rewriting or killing it fails CI.
async function withLiveMcp(host, checks, install) {
  if (host.packageKind !== "nsis") return install();
  const binary = join(host.installDirectory, "openplayer-mcp.exe");
  const profile = resolve(host.directory, "empty-mcp-profile");
  await mkdir(profile);
  await utimes(binary, 946684800, 946684800);
  const before = await stat(binary);
  const hash = await sha256(binary);
  const clients = [];
  try {
    for (let i = 0; i < 2; i++) {
      const client = start(binary, ["--profile", profile], { stdio: ["pipe", "pipe", "inherit"] });
      clients.push(client);
      const { child } = client;
      const lines = [];
      let failure;
      child.stdin.on("error", error => { failure = error; });
      createInterface({ input: child.stdout }).on("line", line => lines.push(line));
      let sequence = 0;
      client.rpc = async (method, params = {}) => {
        const id = method.startsWith("notifications/") ? undefined : ++sequence;
        child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
        if (!id) return;
        const reply = await waitFor(`MCP ${child.pid} ${method}`, () => {
          if (failure) throw failure;
          assert.equal(child.exitCode ?? child.signalCode, null, "MCP exited during upgrade");
          while (lines.length) {
            const message = JSON.parse(lines.shift());
            if (message.method?.startsWith("notifications/")) continue;
            assert.equal(message.id, id);
            assert.ok("result" in message, JSON.stringify(message.error));
            return message;
          }
        }, 10_000);
        return reply.result;
      };
      const info = await client.rpc("initialize", {
        protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "upgrade-smoke", version: "1" },
      });
      assert.equal(info.serverInfo.name, "openplayer");
      await client.rpc("notifications/initialized");
    }
    const probe = () => Promise.all(clients.map(async client => {
      await client.rpc("ping");
      assert.deepEqual((await client.rpc("tools/list")).tools, []);
    }));
    await probe();
    const result = await install();
    await probe();
    assert.equal((await stat(binary)).mtimeMs, before.mtimeMs, "upgrade rewrote the MCP bridge");
    assert.equal(await sha256(binary), hash, "upgrade changed the MCP bridge");
    checks.reusedMcp = { connections: clients.length, sha256: hash };
    return result;
  } finally {
    for (const { child } of clients) child.stdin.end();
    const timer = setTimeout(() => clients.forEach(({ child }) => child.kill()), 3_000);
    await Promise.allSettled(clients.map(client => client.finished));
    clearTimeout(timer);
  }
}

async function verifyRelaunch(host, packagePath, media) {
  const file = join(host.directory, "relaunch.status");
  let result;
  await withFixture(packagePath, targetTag, "current", async (origin) => {
    const player = host.launch(["--smoke-update", "verify", file, media], { OPENPLAYER_TEST_UPDATE_ORIGIN: origin });
    const window = await host.window(player);
    result = await awaitStatus(file, (text) => {
      if (text.includes("error:")) throw new Error(text.trim());
      return text.includes("started:" + newVersion) && text.includes("playing") && /^current$/m.test(text) && text.trim();
    });
    const { code, signal } = await host.close(player, window);
    assert.equal(code, 0, `the upgraded player exited with ${code ?? signal}`);
  });
  return result;
}

async function wayland(host, packagePath, media) {
  const runtime = join(host.directory, "wayland");
  await mkdir(runtime, { mode: 0o700 });
  // Weston's X11 backend supplies a real input seat from Xvfb. The player
  // connects only to the nested Wayland socket, including on software Vulkan.
  const env = { ...host.environment, XDG_RUNTIME_DIR: runtime };
  const socket = "openplayer-test";
  const compositor = start("weston", [
    "--backend=x11-backend.so", "--renderer=pixman", "--socket=" + socket, "--idle-time=0",
  ], { env });
  host.background.push(compositor);
  await waitFor("Wayland socket", async () => {
    if (compositor.child.exitCode !== null || compositor.child.signalCode !== null) throw new Error("Weston exited before creating its Wayland socket");
    return (await stat(join(runtime, socket)).catch(() => null))?.isSocket();
  });
  const file = join(host.directory, "wayland.status");
  let result;
  const requests = await withFixture(packagePath, targetTag, "wayland", async (origin) => {
    const player = host.launch(["--smoke-update", "playback", file, media], {
      ...env, DISPLAY: "", WAYLAND_DISPLAY: socket, OPENPLAYER_TEST_UPDATE_ORIGIN: origin,
    });
    result = await awaitStatus(file, async (text) => {
      await processAlive(player);
      if (text.includes("error:")) throw new Error(text.trim());
      return text.includes("playing") && text.includes("presented") && text.trim();
    });
    await processAlive(player);
    await host.close(player);
  });
  compositor.child.kill();
  return { result, requests };
}

await mkdir(evidenceDirectory, { recursive: true });
const evidence = { tag, targetTag, commit, platform: from.platform, isolatedFeed: true, packages: [] };
if (process.platform === "win32" && process.env.OPENPLAYER_WINDOWS_AUDIO_ENDPOINTS === "0") {
  evidence.audioOutput = "null (no active Windows playback endpoint)";
}
try {
  for (const [index, path] of from.files.entries()) {
    const target = to.files[index];
    const name = basename(path);
    const targetName = basename(target);
    const result = {
      name,
      sha256: from.assets.find((asset) => asset.name === name).sha256,
      target: targetName,
      targetSha256: to.assets.find((asset) => asset.name === targetName).sha256,
      checks: {},
    };
    evidence.packages.push(result);
    const directory = await mkdtemp(join(tmpdir(), "openplayer-upgrade-"));
    const media = await generateMedia(directory);
    const host = new PackageSmokeHost(directory, profileHelper);
    try {
      await host.prepare();
      await host.install(path, oldVersion);
      await host.play(media.video, false);
      await host.play(media.audio, false);
      const original = await host.checksum();
      const before = await host.readProfile(media.audio, "seed");
      const priorAudio = before.history.find((entry) => basename(entry.path) === basename(media.audio));
      assert.ok(priorAudio?.position > 0, "the original player did not persist audio progress");

      if (process.platform === "linux") {
        result.checks.wayland = await wayland(host, target, media.video);
      }
      if (host.packageKind === "deb") await polkit(host, false);
      for (const mode of ["offline", "corrupt", "cancel"]) {
        result.checks[mode] = await attemptUpdate(host, target, mode, media.video);
        await host.assertVersion(oldVersion);
        assert.equal(await host.checksum(), original, `${mode} changed the original executable`);
      }
      if (host.packageKind === "deb") await polkit(host, true);

      let runtimeBefore;
      if (host.packageKind === "nsis") {
        // Both fixture packages bundle the same DLL. Give the installed copy a
        // distinct timestamp so replacing it with identical bytes fails the test.
        const path = join(host.installDirectory, "libmpv-2.dll");
        await utimes(path, 946684800, 946684800);
        runtimeBefore = { path, timestamp: (await stat(path)).mtimeMs, hash: await sha256(path) };
      }
      let upgrade = target;
      if (runtimeBefore) {
        const lite = `OpenPlayer_${newVersion}_x64-update-${runtimeBefore.hash}.exe`;
        upgrade = resolve(targetDirectory, lite);
        const digest = await sha256(upgrade);
        assert.equal(to.assets.find((asset) => asset.name === lite)?.sha256, digest);
        assert.equal((await readFile(`${upgrade}.sha256`, "utf8")).trim(), `${digest}  ${lite}`);
        result.checks.lightweightUpdate = { name: lite, sha256: digest };
      }
      const { downloadedCopy, ...install } = await withLiveMcp(host, result.checks,
        () => attemptUpdate(host, upgrade, "install", media.video));
      result.checks.install = install;
      if (host.packageKind === "dmg") {
        // macOS presents the downloaded DMG in Finder. Perform the operator's
        // drag-and-drop copy from that exact payload into the isolated folder.
        await rm(host.installDirectory, { recursive: true });
        await host.copyFromDmg(downloadedCopy);
      }
      await host.assertVersion(newVersion);
      assert.notEqual(await host.checksum(), original, "upgrade left the old executable in place");
      if (runtimeBefore) {
        assert.equal((await stat(runtimeBefore.path)).mtimeMs, runtimeBefore.timestamp, "upgrade rewrote unchanged libmpv");
        assert.equal(await sha256(runtimeBefore.path), runtimeBefore.hash, "upgrade changed the bundled libmpv contents");
        result.checks.reusedLibmpv = true;
      }
      if (host.packageKind === "appimage") assert.equal(await host.checksum(), await sha256(target));
      result.checks.launchAfterUpgrade = await verifyRelaunch(host, target, media.video);
      const after = await host.readProfile(media.audio);
      assert.deepEqual(after.settings, before.settings, "playback settings changed during upgrade");
      assert.deepEqual(after.retained, before.retained, "shortcuts, folders, privacy or plugins changed");
      assert.deepEqual(after.favorites, before.favorites, "favorites changed during upgrade");
      assert.deepEqual(after.history.find((entry) => basename(entry.path) === basename(media.audio)), priorAudio);
      result.checks.profile = { volume: after.settings.volume, historyRestored: true, favorites: after.favorites?.length ?? null };
    } catch (error) {
      result.error = String(error);
      throw error;
    } finally {
      if (host.packageKind === "deb") await run("sudo", ["rm", "-f", policyPath]);
      await host.cleanup();
    }
  }
} finally {
  await writeEvidence(join(evidenceDirectory, "isolated-upgrade.json"), evidence);
}
