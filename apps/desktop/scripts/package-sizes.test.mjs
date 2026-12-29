import assert from "node:assert/strict";
import { test } from "node:test";
import { packageSizes, packedSizes, previousRelease, summary } from "./package-sizes.mjs";

test("compare only earlier stable releases from the current major series", () => {
  const releases = [
    { tag_name: "v2.5.1" }, { tag_name: "v3.2.0" }, { tag_name: "v3.3.0" },
    { tag_name: "v3.1.10" }, { tag_name: "v3.1.9" }, { tag_name: "v3.1.11-rc.1" },
    { tag_name: "v3.1.11", prerelease: true }, { tag_name: "v3.1.12", draft: true },
  ];
  assert.equal(previousRelease("v3.2.0", releases).tag_name, "v3.1.10");
  assert.equal(previousRelease("v3.0.0", releases), undefined);
});

test("match exact versioned downloads while allowing the OTA runtime digest to change", () => {
  function assets(version, digest, bytes) {
    const prefix = "OpenPlayer_" + version + "_";
    return ["x64-setup.exe", "x64-update-" + digest.repeat(64) + ".exe", "amd64.deb",
      "amd64.AppImage", "arm64.dmg", "x64.dmg", "x64-setup.exe.sha256", "x64-update-test.exe"]
      .map(suffix => ({ name: prefix + suffix, size: bytes }));
  }
  const files = [...assets("4.0.1", "b", 3 * 1024 ** 2), ...assets("4.0.0", "a", 4 * 1024 ** 2)];
  const sizes = packageSizes("v4.0.1", files);
  const before = packageSizes("v4.0.0", files);
  assert.equal(sizes.size, 5);
  assert.equal(before.size, 5);
  const table = summary("v4.0.1", sizes, { tag: "v4.0.0", sizes: before });
  assert.match(table, /macOS arm64 DMG/);
  assert.doesNotMatch(table, /macOS x64 DMG/);
  assert.match(table, /Windows x64 OTA \| 3\.000 \| 4\.000 \| -1,048,576/);
  assert.match(summary("v4.0.1", sizes), /Windows x64 setup \| 3\.000 \| — \| —/);
});

test("report the packed NSIS block sizes using either Windows or Unix line endings", () => {
  const listing = [
    "Path = openplayer-desktop.exe\nSize = \nPacked Size = 9601109",
    "Path = $PLUGINSDIR\\libmpv-2.dll.zst\nSize = 44059502\nPacked Size = 44059502",
    "Path = openplayer-mcp.exe\nSize = 819200\nPacked Size = 284695",
    "Path = thumbnails\\openplayer_thumbnail-ABCDEF1234567890.dll\nSize = 178176\nPacked Size = 89921",
    "Path = uninstall.exe\nSize = 81000\nPacked Size = 79398",
  ].join("\n\n");
  const sizes = packedSizes(listing);
  assert.equal(sizes.size, 4);
  assert.equal(sizes.get("Explorer thumbnails (packed)"), 89921);
  assert.equal(sizes.get("Player (packed)"), 9601109);
  assert.equal(sizes.get("MCP (packed)"), 284695);
  assert.equal(sizes.get("libmpv (packed)"), 44059502);
  assert.deepEqual(packedSizes(listing.replaceAll("\n", "\r\n")), sizes);
  assert.deepEqual(packedSizes(listing.replace("openplayer-mcp.exe", "openplayer-mcp.new")), sizes);
  assert.equal(packedSizes("Path = libmpv-2.dll\nPacked Size = 41786772").get("libmpv (packed)"), 41786772);
});
