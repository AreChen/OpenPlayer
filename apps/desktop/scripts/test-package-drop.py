"""Exercise Windows GPUI package drops with four local official .opplugin files.

Run from the repository root after restoring pinned libmpv. Requires FFmpeg on
PATH and a visible desktop. No Explorer file associations or user profiles are
changed. Supply the directory containing the four SDK 3.5 form guest packages.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[3]
PROBE = "player::player_view::cadence_probe::probe_xemfg_cadence"


def build():
    result = subprocess.run(
        ["cargo", "test", "--locked", "-p", "openplayer-desktop", "--lib",
         "--no-run", "--message-format=json-render-diagnostics"],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    )
    for line in result.stdout.splitlines():
        item = json.loads(line)
        if (item.get("reason") == "compiler-artifact" and item.get("executable")
                and item["profile"]["test"] and "lib" in item["target"]["kind"]):
            return Path(item["executable"])
    raise RuntimeError("Could not find desktop lib test executable")


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--packages", required=True, type=Path, help="directory of local test packages")
    parser.add_argument("--binary", type=Path, help="reuse a previously built desktop lib test executable")
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("the package-drop probe requires Windows")
    packages = args.packages.resolve(strict=True)
    for name in ["iptv", "multi-stream-wall", "media-library", "segment-export"]:
        if not (packages / f"{name}.opplugin").is_file():
            parser.error(f"missing {name}.opplugin in {packages}")
    binary = args.binary.resolve(strict=True) if args.binary else build()
    bench = ROOT / "target/xe-stack-bench"
    bench.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=bench, prefix="package-drop-") as tmp:
        profile = Path(tmp)
        for name in ("roaming", "local", "temp"):
            (profile / name).mkdir()
        media = profile / "drop-test.mp4"
        subprocess.run(
            ["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
             "testsrc2=size=320x180:rate=24:duration=60", "-c:v", "mpeg4", str(media)],
            check=True, timeout=45,
        )
        env = dict(
            os.environ,
            APPDATA=str(profile / "roaming"),
            LOCALAPPDATA=str(profile / "local"),
            TMP=str(profile / "temp"),
            TEMP=str(profile / "temp"),
            OPENPLAYER_WINDOWS_SMOKE_PROFILE="cadence",
            OPENPLAYER_BENCH_CASE="package-drop",
            OPENPLAYER_BENCH_MEDIA=str(media),
            OPENPLAYER_BENCH_PACKAGES=str(packages),
            PATH=str(ROOT / "vendor/native/mpv/windows-x64") + os.pathsep + os.environ["PATH"],
        )
        result = subprocess.run(
            [str(binary), PROBE, "--exact", "--ignored", "--nocapture"],
            cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=90,
        )
        print(result.stdout.decode(errors="replace"), end="")
        result.check_returncode()
        if b"1 passed" not in result.stdout or b"CADENCE end package-drop" not in result.stdout:
            raise RuntimeError("package-drop probe was not executed")


if __name__ == "__main__":
    run()
