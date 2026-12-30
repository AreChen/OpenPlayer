#!/usr/bin/env python3
"""Compare unpacked Linux players on a local Wayland session. Prints JSONL."""

import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


def generate(path, size):
    # Silent, locally generated, limited-range BT.709. No user media required.
    subprocess.run([
        "ffmpeg", "-nostdin", "-loglevel", "error",
        "-f", "lavfi", "-i", f"testsrc2=s={size}:r=60",
        "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo",
        "-t", "18", "-c:v", "libx264", "-preset", "ultrafast", "-threads", "6",
        "-crf", "24", "-g", "60", "-color_range", "tv", "-colorspace", "bt709",
        "-color_trc", "bt709", "-color_primaries", "bt709", "-c:a", "aac",
        "-movflags", "+faststart", str(path),
    ], check=True)


def drm_bytes(value):
    # The kernel chooses a unit for each value, even within one fdinfo file.
    # https://docs.kernel.org/gpu/drm-usage-stats.html
    amount, *unit = value.split()
    return int(amount) * ({"KiB": 1024, "MiB": 1024 ** 2}[unit[0]] if unit else 1)


def snapshot(pid):
    """Sample the host and descendants. Count each DRM client only once."""
    pending = [Path("/proc") / str(pid)]
    seen, clients = set(), {}
    ticks = pss = 0
    worker = False
    while pending:
        process = pending.pop()
        if process in seen:
            continue
        seen.add(process)
        try:
            for listing in process.glob("task/*/children"):
                pending.extend(Path("/proc") / child for child in listing.read_text().split())
            stat = (process / "stat").read_text().rsplit(")", 1)[1].split()
            ticks += int(stat[11]) + int(stat[12])
            worker |= (process / "cmdline").read_bytes().startswith(b"/app/worker\0")
            pss += next(int(line.split()[1]) for line in (process / "smaps_rollup")
                        .read_text().splitlines() if line.startswith("Pss:"))
            for fd in process.glob("fdinfo/*"):
                try:
                    fields = dict(line.split(":", 1) for line in fd.read_text().splitlines()
                                  if line.startswith("drm-") and ":" in line)
                except (FileNotFoundError, ProcessLookupError):
                    continue
                if "drm-client-id" in fields and "drm-driver" in fields:
                    key = fields["drm-driver"], fields.get("drm-pdev"), fields["drm-client-id"]
                    clients[key] = tuple(
                        sum(drm_bytes(value) for name, value in fields.items()
                            if name.startswith("drm-" + kind + "-"))
                        for kind in ("resident", "shared")
                    )
        except (FileNotFoundError, ProcessLookupError, StopIteration):
            # A short-lived helper exited while enumerating the tree.
            continue
    if not worker:
        raise RuntimeError("no sandbox worker, refusing to record an idle player")
    # Multiple clients can share the same allocation. "shared" is a subset
    # of requested bytes and cannot be subtracted from resident bytes.
    resident = sum(pair[0] for pair in clients.values()) / 1024 ** 2
    shared = sum(pair[1] for pair in clients.values()) / 1024 ** 2
    return time.monotonic(), ticks / os.sysconf("SC_CLK_TCK"), pss / 1024, resident, shared


def memory_sample(card):
    """System-wide counters, independent of the per-client DRM totals."""
    available = next(line.split()[1] for line in Path("/proc/meminfo").read_text().splitlines()
                     if line.startswith("MemAvailable:"))
    device = card / "device"
    return {
        "vram": int((device / "mem_info_vram_used").read_text()) / 1024 ** 2,
        "gtt": int((device / "mem_info_gtt_used").read_text()) / 1024 ** 2,
        "available": int(available) / 1024,
    }


def idle_samples(card):
    samples = []
    for _ in range(5):
        samples.append(memory_sample(card))
        time.sleep(0.09)
    return samples


def memory_report(before, playing, after):
    # Compare with both idle periods. Keep the raw medians so that a change
    # in desktop load or a delayed release is visible in the result.
    result = {}
    for key in before[0]:
        pre, play, post = (statistics.median(s[key] for s in samples)
                           for samples in (before, playing, after))
        result[key] = dict(before=round(pre, 2), playing=round(play, 2),
                           after=round(post, 2), delta=round(play - (pre + post) / 2, 2))
    return result


def playback(binary, clip, mode, root, card=None):
    with tempfile.TemporaryDirectory(dir=root) as home, tempfile.TemporaryFile() as log:
        env = dict(os.environ, HOME=home, TMPDIR=home, XDG_DATA_HOME=home + "/data",
                   XDG_CONFIG_HOME=home + "/config", XDG_STATE_HOME=home + "/state",
                   XDG_CACHE_HOME=str(root / "cache"), OPENPLAYER_LINUX_VIDEO=mode)
        env.pop("WAYLAND_DEBUG", None)
        # Accept either usr/bin/openplayer-desktop or a portable directory.
        parent = binary.parent
        lib = (parent.parent if parent.name == "bin" else parent) / "lib"
        if (lib / "libmpv.so.2").is_file():
            env["LD_LIBRARY_PATH"] = str(lib)
        if card:
            idle = idle_samples(card)
            memory = []
        p = subprocess.Popen([binary, clip], env=env, stdout=log, stderr=log)
        try:
            time.sleep(1.9)
            start, before, *_ = snapshot(p.pid)
            measurements = []
            for _ in range(11):
                time.sleep(0.48)
                measurements.append(snapshot(p.pid))
                if card:
                    memory.append(memory_sample(card))
            if p.poll() is not None:
                raise RuntimeError(f"player exited with status {p.returncode}")
        finally:
            if p.poll() is None:
                p.terminate()
                try:
                    p.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()
        log.seek(0)
        messages = log.read()
        shared = b"Vulkan DMA-BUF slot" in messages
        if mode != "software" and (not shared or b"using a memory surface" in messages):
            raise RuntimeError(f"{mode} did not use DMA-BUF for the whole run")
        end, after, *_ = measurements[-1]
        drm = statistics.median(row[3] for row in measurements)
        shared_drm = statistics.median(row[4] for row in measurements)
        result = dict(cpu=round(100 * (after - before) / (end - start), 2),
                      pss_mib=round(statistics.median(row[2] for row in measurements), 2),
                      drm_client_mib=round(drm, 2) if drm else None,
                      drm_shared_mib=round(shared_drm, 2) if drm else None,
                      shared=shared)
        if card:
            time.sleep(0.7)
            result["card"] = str(card)
            result["system_mib"] = memory_report(idle, memory, idle_samples(card))
        return result


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("baseline", type=Path)
    cli.add_argument("candidate", type=Path)
    cli.add_argument("--rounds", type=int, default=3)
    cli.add_argument("--amdgpu-card", type=Path, metavar="PATH",
                     help="also sample global VRAM, GTT and MemAvailable, e.g. /sys/class/drm/card1")
    args = cli.parse_args()
    if not os.environ.get("WAYLAND_DISPLAY") or args.rounds < 1:
        cli.error("run in a Wayland session and specify a positive round count")
    if args.amdgpu_card:
        try:
            memory_sample(args.amdgpu_card)
        except (OSError, ValueError, StopIteration) as exc:
            cli.error(f"cannot read AMDGPU or system memory counters: {exc}")
    cases = [
        ("baseline", args.baseline, "software"),
        ("control", args.candidate, "software"),
        ("vaapi", args.candidate, "vulkan"),
        ("video", args.candidate, "vulkan-video"),
    ]
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        for size in ("3840x2160", "1920x1080"):
            clip = root / f"{size}.mp4"
            generate(clip, size)
            for i in range(args.rounds):
                for case, binary, mode in (cases if i % 2 == 0 else reversed(cases)):
                    data = playback(binary.resolve(strict=True), clip, mode, root, args.amdgpu_card)
                    print(json.dumps(dict(size=size, case=case, run=i+1, **data)), flush=True)
                    time.sleep(0.5)


if __name__ == "__main__":
    main()
