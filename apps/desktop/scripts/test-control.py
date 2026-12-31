"""Windows desktop and MCP smoke test, using only generated media and temporary profiles.

Build openplayer-desktop and openplayer-mcp with --release first. Requires Python
3.10+, FFmpeg and ffprobe on PATH, an interactive desktop and pinned libmpv.
"""

import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
from queue import Empty, Queue
import shutil
import subprocess
from tempfile import TemporaryDirectory
from threading import Event, Thread
import time
import uuid

ROOT = Path(__file__).resolve().parents[3]


def check(condition, message):
    if not condition:
        raise AssertionError(message)


def fixture(folder):
    folder.mkdir()
    (folder / "sample.en.srt").write_text(
        "1\n00:00:00,500 --> 00:00:01,250\nHello OpenPlayer\n\n"
        "2\n00:00:03,000 --> 00:00:04,500\nSecond subtitle\n", encoding="utf-8"
    )
    subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
         "testsrc2=size=320x180:rate=10:duration=30", "-i", "sample.en.srt",
         "-map", "0:v", "-map", "1:s", "-c:v", "mpeg4", "-c:s", "srt", "sample.mkv"],
        cwd=folder, check=True, timeout=45,
    )
    subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-i", "sample.mkv",
         "-map", "0", "-c:v", "copy", "-c:s", "mov_text", "second.mp4"],
        cwd=folder, check=True, timeout=45,
    )


def windows(pid):
    """Only enumerate top-level windows belonging to our Popen child."""
    handles = []
    callback = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    @callback
    def visit(hwnd, unused):
        owner = wintypes.DWORD()
        ctypes.windll.user32.GetWindowThreadProcessId(wintypes.HWND(hwnd), ctypes.byref(owner))
        if owner.value == pid and ctypes.windll.user32.IsWindowVisible(wintypes.HWND(hwnd)):
            handles.append(hwnd)
        return True

    ctypes.windll.user32.EnumWindows(visit, 0)
    return handles


def wait_for(description, probe, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = probe()
        if result:
            return result
        time.sleep(0.12)
    raise TimeoutError(description)


@contextmanager
def desktop(binary, env, *media):
    child = subprocess.Popen([binary, *media], env=env, stdin=subprocess.DEVNULL)

    def ready():
        check(child.poll() is None, f"Desktop exited with code {child.returncode}")
        return windows(child.pid)

    try:
        wait_for("Desktop window did not appear", ready)
        yield child
        ready()
    finally:
        if child.poll() is None:
            for hwnd in windows(child.pid):
                ctypes.windll.user32.PostMessageW(wintypes.HWND(hwnd), 0x0010, 0, 0)  # WM_CLOSE
            try:
                child.wait(timeout=8)
            except subprocess.TimeoutExpired:
                child.terminate()
                child.wait(timeout=5)


class Client:
    def __init__(self, child):
        self.child = child
        self.seq = 0
        self.lines = Queue()
        self.changed = Event()
        Thread(target=self._drain, daemon=True).start()
        info = self.rpc("initialize", {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "openplayer-smoke", "version": "1"},
        })
        check(info["serverInfo"]["name"] == "openplayer", "Wrong MCP endpoint")
        check(info["capabilities"]["tools"]["listChanged"], "MCP tool notifications unavailable")
        self.send({"method": "notifications/initialized"})

    def _drain(self):
        try:
            for line in self.child.stdout:
                msg = json.loads(line)
                if msg.get("method") == "notifications/tools/list_changed" and "id" not in msg:
                    self.changed.set()
                else:
                    self.lines.put(msg)
        finally:
            self.lines.put(None)

    def send(self, data):
        message = json.dumps({"jsonrpc": "2.0", **data}) + "\n"
        self.child.stdin.write(message.encode("utf-8"))
        self.child.stdin.flush()

    def rpc(self, method, params=None):
        self.seq += 1
        self.send({"id": self.seq, "method": method, "params": params or {}})
        try:
            msg = self.lines.get(timeout=30)
        except Empty as exc:
            raise TimeoutError(f"MCP timeout on {method}") from exc
        check(msg, "MCP exited unexpectedly")
        check(msg.get("id") == self.seq and "result" in msg, f"Invalid reply to {method}")
        return msg["result"]

    def tools(self):
        return {tool["name"] for tool in self.rpc("tools/list")["tools"]}

    def call(self, tool, denied=False, **arguments):
        result = self.rpc("tools/call", {"name": tool, "arguments": arguments})
        check(result["isError"] == denied, f"Unexpected result for {tool}: {str(result['content'][0])[:240]}")
        if denied:
            return result["content"][0]["text"]
        data = result["structuredContent"]
        if tool == "frame_read":
            images = [x for x in result["content"] if x["type"] == "image"]
            check(len(images) == len(data["frames"]) == 1, "Duplicate frame was not eliminated")
            jpeg = base64.b64decode(images[0]["data"], validate=True)
            check(images[0]["mimeType"] == "image/jpeg" and jpeg.startswith(b"\xff\xd8")
                  and jpeg.endswith(b"\xff\xd9") and len(jpeg) == data["bytes"], "Invalid JPEG payload")
        return data

    def state(self, condition, description):
        state = None

        def probe():
            nonlocal state
            state = self.call("player_state")
            return state if condition(state) else None

        try:
            return wait_for(description, probe)
        except TimeoutError as error:
            raise TimeoutError(f"{description}. Last state {state}") from error


@contextmanager
def client(binary, env, profile):
    child = subprocess.Popen([binary, "--profile", profile], env=env,
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        yield Client(child)
    finally:
        child.stdin.close()
        try:
            child.wait(timeout=5)
        except subprocess.TimeoutExpired:
            child.terminate()
            child.wait(timeout=5)
        child.stdout.close()


@contextmanager
def launched_desktop(mcp, other):
    # Restrict cleanup to direct children of these two disposable bridges.
    def children():
        query = ("Get-CimInstance Win32_Process -Filter "
                 f'"Name=\'openplayer-desktop.exe\' AND (ParentProcessId={mcp.child.pid} OR '
                 f'ParentProcessId={other.child.pid})" | Select-Object -ExpandProperty ProcessId')
        return [int(pid) for pid in subprocess.check_output(
            ["powershell.exe", "-NoProfile", "-Command", query], timeout=10).split()]

    try:
        with ThreadPoolExecutor(max_workers=2) as pool:
            results = list(pool.map(lambda c: c.call("player_launch"), [mcp, other]))
        check(all(r["ready"] for r in results) and sum(r["started"] for r in results) == 1,
              "Two bridges must share a single desktop")
        check(not mcp.call("player_launch")["started"], "Repeated launch opened another player")
        pids = children()
        check(len(pids) == 1 and windows(pids[0]), "Expected one visible desktop")
        yield (mcp, other) if results[0]["started"] else (other, mcp)
    finally:
        for pid in children():
            for hwnd in windows(pid):
                ctypes.windll.user32.PostMessageW(wintypes.HWND(hwnd), 0x0010, 0, 0)
        wait_for("Launched player did not close", lambda: not children(), timeout=12)


@contextmanager
def host_job(child):
    """Model a Windows client that releases its whole process tree on shutdown."""
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateJobObjectW.restype = wintypes.HANDLE
    job = wintypes.HANDLE(kernel.CreateJobObjectW(None, None))
    if not job:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        # JOBOBJECT_EXTENDED_LIMIT_INFORMATION on Windows x64. LimitFlags
        # follows the two LARGE_INTEGER time limits in BasicLimitInformation.
        check(ctypes.sizeof(ctypes.c_void_p) == 8, "Expected a 64-bit Python")
        limits = (wintypes.DWORD * 36)()
        limits[4] = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        if not kernel.SetInformationJobObject(job, 9, ctypes.byref(limits), ctypes.sizeof(limits)):
            raise ctypes.WinError(ctypes.get_last_error())
        if not kernel.AssignProcessToJobObject(job, wintypes.HANDLE(int(child._handle))):
            raise ctypes.WinError(ctypes.get_last_error())
        yield
    finally:
        kernel.CloseHandle(job)


@contextmanager
def shell_profile():
    # Inherit the user's AppData ACL like a normal installation. A 0700
    # TemporaryDirectory created by an elevated runner can exclude Explorer.
    base = Path(os.environ["APPDATA"]) / f"dev.openplayer.gpui-smoke-{uuid.uuid4().hex}"
    base.mkdir()
    try:
        check(base.resolve().parent == base.parent.resolve(),
              "Roaming data was virtualized. Run this check from an unpackaged desktop terminal.")
        yield base
    finally:
        shutil.rmtree(base)


def exercise_host_exit(binaries):
    """Requires the interactive Windows shell and uses a disposable sibling profile."""
    server = binaries / "openplayer-mcp.exe"
    env = os.environ.copy()
    env.pop("OPENPLAYER_WINDOWS_SMOKE_PROFILE", None)
    with shell_profile() as base:
        profile = base / "storage"
        profile.mkdir()
        (profile / "control.json").write_text('{"enabled":true}', encoding="utf-8")
        media = base / "samples"
        fixture(media)
        keys = []
        try:
            with client(server, env, profile) as starter:
                with host_job(starter.child):
                    for name in ("sample.mkv", "second.mp4"):
                        result = starter.call("player_launch", newInstance=bool(keys))
                        key = result["instanceId"]
                        check(result["started"] and result["ready"] and key not in keys, "Bad launch")
                        keys.append(key)
                        starter.call("queue_open", instanceId=key, paths=[str(media / name)])
                        wait_for("Playback not started", lambda: starter.call("player_state", instanceId=key)["playing"])
                    before = {k: starter.call("player_state", instanceId=k) for k in keys}
                starter.child.wait(timeout=5)
            time.sleep(1)
            with client(server, env, profile) as current:
                listed = current.call("player_instances")["instances"]
                check({s["instanceId"] for s in listed} == set(keys), "Lost instances after host exit")
                current.call("player_close", denied=True)
                for key in keys:
                    state = current.call("player_state", instanceId=key)
                    check(state["playing"] and state["position"] > before[key]["position"]
                          and state["mediaGeneration"] == before[key]["mediaGeneration"],
                          "Playback did not survive reconnect")
                a, b = keys
                current.call("playback", instanceId=a, mediaGeneration=before[a]["mediaGeneration"], action="pause")
                wait_for("Target did not pause", lambda: not current.call("player_state", instanceId=a)["playing"])
                check(current.call("player_state", instanceId=b)["playing"], "Paused the other player")
                for key in keys:
                    check(current.call("player_close", instanceId=key,
                                       mediaGeneration=before[key]["mediaGeneration"])["closed"], "Close failed")
                    current.call("player_state", instanceId=key, denied=True)
                    if key == a:
                        reused = current.call("player_launch")
                        check(not reused["started"] and reused["instanceId"] == b
                              and current.call("player_state", instanceId=b)["playing"],
                              "Remaining player was stopped or replaced")
                check(current.call("player_instances")["instances"] == [], "Player left open")
                print("PASS Windows job exit, two continuing videos, reconnect, targeted pause and close", flush=True)
        finally:
            with client(server, env, profile) as cleanup:
                for item in cleanup.call("player_instances")["instances"]:
                    cleanup.call("player_close", instanceId=item["instanceId"])
            wait_for("Session files still open", lambda: not list((profile / "ai-sessions").glob("*.json")))


def exercise_instances(mcp, root):
    """One cached client, two players. No discovery or reconnect during control."""
    instances = set()

    def launch(extra=False):
        result = mcp.call("player_launch", newInstance=extra)
        check(result["started"] and result["ready"], "Instance did not start")
        key = result["instanceId"]
        check(key not in instances, "Duplicate instance")
        instances.add(key)
        return key

    def close(key):
        result = mcp.call("player_close", instanceId=key)
        check(result == {"closed": True, "instanceId": key}, "Unconfirmed shutdown")
        instances.remove(key)

    def state(key):
        result = mcp.call("player_state", instanceId=key)
        check(result["instanceId"] == key, "Wrong instance reply")
        return result

    try:
        a, b = launch(), launch(True)
        for tool in ("player_state", "player_close", "player_launch", "player_monitor"):
            mcp.call(tool, denied=True)
        mcp.call("player_monitor", instanceId=a, visible=True)
        check(state(a)["monitorVisible"] and not state(b)["monitorVisible"],
              "Monitor changed the wrong window")
        mcp.call("player_monitor", instanceId=a, visible=False)
        for key, filename in [(a, "sample.mkv"), (b, "second.mp4")]:
            mcp.call("queue_open", instanceId=key, paths=[str(Path(root) / filename)])
            wait_for("No playback in instance", lambda: state(key)["playing"])
        summaries = mcp.call("player_instances")["instances"]
        check({s["instanceId"] for s in summaries} == instances, "Missing open instance")
        titles = {s["instanceId"]: s["title"] for s in summaries}
        check("sample" in titles[a] and "second" in titles[b], "Wrong instance titles")
        check(mcp.call("queue_list", instanceId=b)["items"] == [titles[b]], "Wrong instance queue")
        generation = state(a)["mediaGeneration"]
        mcp.call("player_close", denied=True, instanceId=a, mediaGeneration=generation+1)
        mcp.call("playback", denied=True, action="pause", mediaGeneration=generation)
        mcp.call("playback", instanceId=a, action="pause", mediaGeneration=generation)
        wait_for("Pause failed", lambda: not state(a)["playing"])
        pos = state(b)["position"]
        wait_for("Second instance stalled", lambda: state(b)["position"] > pos + 0.3)
        mcp.call("playback", instanceId=a, action="play", mediaGeneration=generation)
        wait_for("Resume failed", lambda: state(a)["playing"])
        mcp.call("playback", instanceId=a, action="stop", mediaGeneration=generation)
        wait_for("Stop failed", lambda: not state(a)["loaded"])
        diagnostics = mcp.call("player_diagnostics", instanceId=a)
        check(diagnostics["videoBitrateBps"] is None and diagnostics["audioBitrateBps"] is None,
              "Stopped playback retained old stream rates")
        check(state(b)["playing"], "Stopped the wrong instance")
        close(a)
        mcp.call("player_state", instanceId=a, denied=True)
        mcp.call("player_close", instanceId=a, denied=True)
        check(mcp.call("player_state")["instanceId"] == b and state(b)["playing"],
              "Closing one window affected its sibling")
        close(b)
        c = launch()
        check(c not in (a, b), "Stale instance ID reused")
        mcp.call("queue_open", instanceId=c, paths=[str(Path(root) / "second.mp4")])
        wait_for("Playback after relaunch failed", lambda: state(c)["playing"])
        close(c)
        check(not mcp.call("player_instances")["instances"], "Unclosed test instance")
        print("PASS cached tools, two players, targeted pause/resume/stop/close and relaunch", flush=True)
    finally:
        for key in list(instances):
            try:
                close(key)
            except Exception as exc:
                print(f"Test player cleanup: {exc}", flush=True)


def exercise(mcp, root, outside, captures):
    expected = {"media_scan", "media_probe", "queue_open", "player_state", "playback",
                "player_monitor", "player_diagnostics",
                "subtitle_tracks", "subtitle_read", "frame_read", "setting_set", "track_select"}
    tools = wait_for("Enabled MCP service unavailable", mcp.tools)
    check(expected | {"history_list", "plugin_catalog", "plugin_install"} <= tools,
          "A single enabled flag must expose all built-in tools")
    check(mcp.call("media_roots")["folders"], "Missing local media locations")
    check("items" in mcp.call("history_list"), "History unavailable")
    mcp.call("media_scan", denied=True, path=str(Path(root) / ".."))
    mcp.call("media_probe", denied=True, path=outside + ".json")
    mcp.call("queue_open", denied=True, paths=["relative.mp4"])
    listing = mcp.call("media_scan", path=root)
    files = {Path(item["path"]).suffix: item["path"] for item in listing["items"]}
    check(listing["total"] == 2 and set(files) == {".mkv", ".mp4"}, "Unexpected media listing")
    mkv, mp4 = files[".mkv"], files[".mp4"]
    media = mcp.call("media_probe", path=mkv)["media"]
    check(media["video"]["width"] == 320 and media["video"]["height"] == 180, "Probe size mismatch")
    print("PASS single switch, local media, history and invalid path rejection", flush=True)

    for path in (mkv, mp4):
        tracks = mcp.call("subtitle_tracks", path=path)["tracks"]
        check(len(tracks) == (2 if path == mkv else 1), "Missing text tracks")
        for track in tracks:
            first = mcp.call("subtitle_read", path=path, track=track["id"], query={"limit": 1})
            check(first["complete"] and first["nextOffset"] == 1 and first["total"] == 2
                  and first["cues"] == [{"startMs": 500, "endMs": 1250, "text": "Hello OpenPlayer"}],
                  "Incorrect subtitle timing or pagination")
            second = mcp.call("subtitle_read", path=path, track=track["id"],
                              query={"offset": first["nextOffset"]})
            check(second["cues"][0]["startMs"] == 3000 and second["nextOffset"] is None,
                  "Unexpected second page")
    mcp.call("subtitle_read", path=mkv, track="sidecar:../other.srt", denied=True)
    print("PASS SRT, MKV, MP4 subtitle timing and pages", flush=True)

    mcp.call("queue_open", paths=[mkv, mp4])
    loaded = mcp.state(lambda s: s["loaded"] and s["playing"] and s["duration"] > 20,
                       "Playback did not start")
    generation = loaded["mediaGeneration"]
    check(mcp.call("queue_list")["total"] == 2, "Queue replacement failed")
    check(not loaded["monitorVisible"], "The monitor should be off by default")
    for _ in range(2):
        check(mcp.call("player_monitor", visible=True)["visible"], "Show toggled the monitor off")
    mcp.call("player_monitor", visible="false", denied=True)
    mcp.call("player_monitor", toggle=True, denied=True)
    check(mcp.call("player_monitor")["visible"], "Query or invalid input toggled the monitor")
    wait_for("No packet bitrate after video keyframes",
             lambda: mcp.call("player_diagnostics")["videoBitrateBps"])
    mcp.call("player_monitor", visible=False)
    stats = mcp.call("player_diagnostics")
    check(not stats["monitorVisible"] and stats["videoBitrateBps"] > 0
          and stats["audioBitrateBps"] is None, "Wrong live rates for video without audio")
    print("PASS performance monitor visibility and live video bitrate", flush=True)
    for _ in range(2):
        mcp.call("playback", action="pause", mediaGeneration=generation)
        mcp.state(lambda s: not s["playing"], "Pause did not stick")
    subtitles = [t for t in loaded["tracks"] if t["kind"] == "subtitle"]
    check(subtitles, "Player found no text track")
    mcp.call("track_select", kind="subtitle", mediaGeneration=generation)
    mcp.state(lambda s: not any(t["selected"] for t in s["tracks"] if t["kind"] == "subtitle"),
              "Could not turn off subtitles")
    selected = subtitles[0]["id"]
    mcp.call("track_select", kind="subtitle", mediaGeneration=generation, id=selected)
    mcp.state(lambda s: any(t["selected"] and t["id"] == selected
                            for t in s["tracks"] if t["kind"] == "subtitle"),
              "Could not select a subtitle track")
    mcp.call("playback", action="seek", seconds=6, mediaGeneration=generation)
    before = mcp.state(lambda s: not s["playing"] and abs(s["position"] - 6) < 0.25,
                       "Paused seek failed")
    mcp.call("setting_set", key="speed", value=1.25)
    mcp.state(lambda s: s["speed"] == 1.25, "Speed setting failed")
    frames = mcp.call("frame_read", path=mp4, timesMs=[1211, 1211], width=160, height=90,
                      crop={"x": 8, "y": 8, "width": 120, "height": 64})
    frame = frames["frames"][0]
    check(frame["width"] == 120 and frame["height"] == 64 and len(frames["duplicates"]) == 1
          and frame["actualMs"] % 100 == 0 and abs(frame["actualMs"] - 1211) <= 100,
          "Wrong frame size, timestamp or deduplication")
    mcp.call("frame_read", path=mp4, timesMs=[1000], maxBytes=1, denied=True)
    after = mcp.call("player_state")
    check(not after["playing"] and after["mediaGeneration"] == generation
          and abs(after["position"] - before["position"]) < 0.1, "Frame read moved playback")
    if captures:
        exercise_media_plugins(mcp, generation, mp4, subtitles, captures)
    mcp.call("playback", action="next", mediaGeneration=generation)
    mcp.state(lambda s: s["loaded"] and s["mediaGeneration"] != generation, "Queue did not advance")
    mcp.call("playback", action="pause", mediaGeneration=generation, denied=True)
    print("PASS repeated pause, subtitle selection, seek, speed, independent JPEG frames, stale request rejection",
          flush=True)


def inspect_output(directory, pattern, duration=None):
    patterns = (pattern,) if isinstance(pattern, str) else pattern

    def probe():
        files = [path for glob in patterns for path in directory.glob(glob)]
        if len(files) != 1 or files[0].stat().st_size == 0:
            return None
        info = subprocess.run(
            ["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
             "stream=width,height:format=duration", "-of", "json", files[0]],
            capture_output=True, timeout=5,
        )
        if info.returncode:
            return None
        data = json.loads(info.stdout)
        if not data.get("streams"):
            return None
        video = data["streams"][0]
        check(video["width"] == 320 and video["height"] == 180, "Wrong capture dimensions")
        if duration:
            seconds = float(data.get("format", {}).get("duration", 0))
            if not duration[0] <= seconds <= duration[1]:
                return None
        return files[0]

    return wait_for(f"Missing or invalid capture {pattern}", probe, timeout=10)


def exercise_media_plugins(mcp, generation, other_video, subtitles, captures):
    wait_for("Capture plugin unavailable", lambda: "plugin_capture_tools_screenshot" in mcp.tools())
    check(captures.is_dir() and not any(captures.iterdir()), "Expected empty isolated captures folder")
    sidecar = next(t for t in subtitles if t["language"] == "en")
    mcp.call("track_select", kind="subtitle", id=sidecar["id"], mediaGeneration=generation)
    mcp.state(lambda s: any(t["kind"] == "subtitle" and t["selected"] and t["id"] == sidecar["id"]
                            for t in s["tracks"]), "Sidecar not selected")
    check(mcp.call("plugin_subtitle_typography_scale", scale=1.25)["ok"], "Subtitle scale failed")
    segments = mcp.call("plugin_ai_subtitles_segments")["segments"]
    check(len(segments) == 2 and segments[0]["text"] == "Hello OpenPlayer"
          and segments[1]["startMs"] == 3000, "Incorrect transcript")
    print("PASS subtitle typography and timestamped transcript", flush=True)

    mcp.call("playback", action="seek", seconds=0.8, mediaGeneration=generation)
    mcp.state(lambda s: not s["playing"] and 0.5 <= s["position"] <= 1.2,
              "Failed to seek to the subtitle")
    check(mcp.call("plugin_capture_tools_screenshot")["ok"], "Screenshot failed")
    inspect_output(captures, "OpenPlayer-*")
    mcp.call("plugin_segment_export_export", startMs=4000, endMs=3000, denied=True)
    check(mcp.call("plugin_segment_export_export", startMs=1000, endMs=3000)["ok"],
          "Clip export failed")
    # FFmpeg uses the export queue name. The native fallback uses the clip name.
    inspect_output(captures, ("OpenPlayer-export-*.mp4", "OpenPlayer-clip-*.mp4"), (1.65, 2.35))
    print("PASS screenshot and two-second export in isolated capture folder", flush=True)

    mcp.call("playback", action="play", mediaGeneration=generation)
    start = mcp.state(lambda s: s["playing"], "Playback unavailable for recording")["position"]
    check(mcp.call("plugin_capture_tools_start")["ok"], "Recording failed to start")
    mcp.state(lambda s: s["recording"], "Expected recording")
    mcp.call("player_close", denied=True, mediaGeneration=generation)
    mcp.call("frame_read", path=other_video, timesMs=[4000], width=160, height=90)
    mcp.state(lambda s: s["playing"] and s["position"] >= start + 3, "Playback stalled during recording")
    sealed = mcp.call("plugin_capture_tools_stop")
    check(sealed["status"] in {"accepted", "succeeded"}, "Recording stop failed")
    inspect_output(captures, "OpenPlayer-recording-*", (0.2, 15))
    mcp.call("playback", action="pause", mediaGeneration=generation)
    mcp.state(lambda s: not s["playing"], "Pause after recording failed")
    print("PASS local recording with concurrent independent frame read", flush=True)

    for name in ("dlssnr", "xefg"):
        status = mcp.call(f"plugin_{name}_status")
        check(not status["available"] and not status["enabled"],
              f"Unexpected {name} availability without runtime")
        reason = mcp.call(f"plugin_{name}_set", enabled=True, denied=True)
        check("runtime" in reason.lower(), f"{name} failure lacks runtime reason: {reason}")
    print("PASS DLSS NR and XeFG unavailable without local runtimes", flush=True)


def exercise_plugins(mcp, root):
    library = "dev.openplayer.media.library"
    wait_for("Media Library did not register", lambda: "plugin_media_library_scan" in mcp.tools())
    installed = mcp.call("plugin_list")["plugins"]
    check(any(p["id"] == library for p in installed), "Missing library")
    mcp.call("plugin_media_library_scan", denied=True, folder=root + "\\..")
    result = mcp.call("plugin_media_library_scan", folder=root)
    check(result["scanned"] == result["total"] == 2, "Unexpected library index size")
    first = mcp.call("plugin_media_library_list", source=result["source"], limit=1)
    check(len(first["items"]) == first["nextOffset"] == 1, "Unexpected preview page")
    second = mcp.call("plugin_media_library_list", source=result["source"], offset=first["nextOffset"], limit=1)
    check(second["nextOffset"] == second["total"] == 2 and first["items"] != second["items"],
          "Unexpected library continuation")
    listing = mcp.call("capability_call", capability="library.search", provider=library,
                       input={"query": "", "offset": 0})
    item = listing["items"][0]
    ids = {entry["id"] for entry in mcp.call("media_scan", path=root)["items"]}
    details = mcp.call("plugin_media_library_details", id=item["id"])
    check(listing["total"] == 2 and details["mediaId"] in ids, "Library and host media handles differ")
    mcp.call("plugin_media_library_annotate", id=item["id"], title="Sample",
             summary="Generated local fixture")
    saved = mcp.call("plugin_media_library_search", query="", offset=0)
    saved_item = next(entry for entry in saved["items"] if entry["id"] == item["id"])
    check(saved_item["summarized"] and not saved_item["manual"],
          "Guest did not persist the annotation")
    mcp.call("plugin_media_library_play", denied=True, id="unknown")
    previous = mcp.call("player_state")["mediaGeneration"]
    mcp.call("plugin_media_library_play", id=item["id"])
    mcp.state(lambda s: s["loaded"] and s["mediaGeneration"] != previous,
              "Library play did not load new media")
    print("PASS plugin registry, Wasm scan, capability call, isolated storage and play", flush=True)


def exercise_queue(binaries, base, bridge=None):
    """Exercise the shipped stdio bridge in two fresh profiles, without touching user settings."""
    app = binaries / "openplayer-desktop.exe"
    server = bridge.resolve() if bridge else binaries / "openplayer-mcp.exe"
    helper = binaries / "examples/package-profile.exe"
    check(app.is_file() and server.is_file() and helper.is_file(),
          "Build openplayer-desktop, openplayer-mcp and --example package-profile first")
    media = base / "fixtures"
    fixture(media)
    clips = [media / f"节目 E{i}.mp4" for i in (10, 2, 1, 3)]
    for path in clips:
        shutil.copyfile(media / "second.mp4", path)
    env = dict(os.environ, APPDATA=str(base), LOCALAPPDATA=str(base), USERPROFILE=str(base),
               HOME=str(base), OPENPLAYER_WINDOWS_SMOKE_PROFILE="queue")
    env["PATH"] = str(ROOT / "vendor/native/mpv/windows-x64") + os.pathsep + env["PATH"]
    profile = base / "dev.openplayer.gpui-smoke-queue" / "storage"
    profile.mkdir(parents=True)
    (profile / "control.json").write_text('{"enabled":true}', encoding="utf-8")
    with desktop(app, env), client(server, env, profile) as mcp:
        wait_for("No MCP player", lambda: mcp.call("player_instances")["instances"])
        check({"queue_edit", "queue_list", "queue_upcoming", "queue_open"} <= mcp.tools(), "Missing queue tools")
        mcp.call("queue_open", paths=[str(p) for p in clips[:3]])
        generation = mcp.state(lambda s: s["loaded"], "Queue failed to start")["mediaGeneration"]
        mcp.call("playback", action="pause", mediaGeneration=generation)
        mcp.state(lambda s: not s["playing"], "Could not pause playlist")
        page = mcp.call("queue_list")
        first, second, third = [e["id"] for e in page["entries"]]
        check(page["items"] == [p.name for p in clips[:3]] and page["currentId"] == first
              and "fixtures" not in json.dumps(page), "Queue labels or selected ID invalid")
        rev = page["queueRevision"]
        mcp.call("queue_edit", action="move", id=second, to=0, queueRevision=rev)
        mcp.call("queue_edit", action="remove", id=third, queueRevision=rev, denied=True)
        mcp.call("queue_upcoming", queueRevision=rev, denied=True)
        mcp.call("queue_open", paths=[str(clips[3])], queueRevision=rev, denied=True)
        mcp.call("queue_open", paths=[str(clips[3])], append="false", denied=True)
        mcp.call("playback", action="select", mediaGeneration=generation,
                 index=0, queueRevision=rev, denied=True)
        moved = mcp.call("queue_list")
        check(moved["currentId"] == first and moved["index"] == 1 and moved["total"] == 3,
              "Reorder changed the current item or stale mutation succeeded")

        def edit(action, **args):
            return mcp.call("queue_edit", action=action,
                            queueRevision=mcp.call("queue_list")["queueRevision"], **args)

        edit("remove", id=first, denied=True)
        edit("move", id=third, to=3, denied=True)
        edit("sort", by="name")
        wait_for("Sort did not finish", lambda: not mcp.call("queue_list")["sortPending"])
        ordered = mcp.call("queue_list")
        check([e["id"] for e in ordered["entries"]] == [third, second, first]
              and ordered["mediaGeneration"] == generation, "Natural sort restarted playback or lost IDs")
        edit("mode", shuffle=True, end="one")
        mode = mcp.call("player_state")
        check(mode["shuffle"] and mode["loop"] == "one", "Combined mode not applied")
        edit("mode", shuffle=True, end="through")
        edit("playNext", id=third)
        upcoming = mcp.call("queue_upcoming")
        check(upcoming["entries"][0]["id"] == third
              and upcoming == mcp.call("queue_upcoming"), "Priority or shuffle changed on read")
        edit("save", name="Queue check")
        edit("remove", id=second)
        mcp.call("queue_open", append=True, paths=[str(clips[3])],
                 queueRevision=mcp.call("queue_list")["queueRevision"])
        check(mcp.call("queue_list", offset=2)["items"] == [clips[3].name], "Append failed")
        mcp.call("playback", action="next", mediaGeneration=generation)
        mcp.state(lambda s: s["loaded"] and s["currentId"] == third, "Skipped priority item")
        edit("select", id=first)
        mcp.state(lambda s: s["loaded"] and s["currentId"] == first, "Wrong entry selected")
        edit("restore", name="Queue check")
        check(mcp.call("queue_list")["items"] == ordered["items"], "Saved order changed")
        edit("select", id=first, denied=True)
        print("PASS queue IDs, revisions, natural sort, mode, priority, append and snapshots", flush=True)

    env["OPENPLAYER_WINDOWS_SMOKE_PROFILE"] = "queue-private"
    private = base / "dev.openplayer.gpui-smoke-queue-private" / "storage"
    private.mkdir(parents=True)
    subprocess.run([helper, "seed-private", private, clips[0]], env=env, timeout=20, check=True)
    (private / "control.json").write_text('{"enabled":true}', encoding="utf-8")
    with desktop(app, env, *clips[:2]), client(server, env, private) as mcp:
        wait_for("Private desktop never registered",
                 lambda: list((private / "ai-sessions").glob("*.json")))
        check(not mcp.tools(), "Private queue exposed tool discovery")
        for tool, args in [
            ("queue_list", {}),
            ("queue_upcoming", {}),
            ("queue_edit", {"queueRevision": 1, "action": "save", "name": "Blocked"}),
        ]:
            error = mcp.call(tool, denied=True, **args)
            check("private" in error.lower(), "Unexpected reason for private rejection")
        check(not (private / "automation.json").exists(), "Private queue snapshot was written")
        print("PASS private queue hidden from discovery, reads and writes blocked", flush=True)


def run(binaries, base, plugins, packages, helper):
    from nt import _getfinalpathname

    app, server = (binaries / f"openplayer-{name}.exe" for name in ("desktop", "mcp"))
    check(app.is_file() and server.is_file(), "Build openplayer-desktop and openplayer-mcp first")
    profile = base / "dev.openplayer.gpui-smoke-control" / "storage"
    profile.mkdir(parents=True)
    env = dict(os.environ, APPDATA=str(base), LOCALAPPDATA=str(base), USERPROFILE=str(base),
               HOME=str(base), OPENPLAYER_WINDOWS_SMOKE_PROFILE="control")
    env["PATH"] = str(ROOT / "vendor/native/mpv/windows-x64") + os.pathsep + env["PATH"]
    with desktop(app, env), client(server, env, profile) as mcp:
        check(not mcp.tools(), "Tools available without opt-in")
        mcp.call("player_state", denied=True)
        mcp.call("player_launch", denied=True)
        check(not any((profile / "ai-sessions").glob("*.json")), "Disabled host started the IPC service")
    print("PASS disabled by default", flush=True)

    # Exercise the default profile layout without any smoke launcher variables.
    normal = base / "dev.openplayer.app" / "storage"
    normal.mkdir(parents=True)
    (normal / "control.json").write_text('{"enabled":true}', encoding="utf-8")
    external = env.copy()
    del external["OPENPLAYER_WINDOWS_SMOKE_PROFILE"]
    with client(server, external, normal) as a, client(server, external, normal) as b:
        with launched_desktop(a, b) as (starter, survivor):
            starter.child.stdin.close()
            check(starter.child.wait(timeout=5) == 0, "Starting bridge failed to exit")
            try:
                check(starter.lines.get(timeout=5) is None, "Expected EOF after bridge exit")
            except Empty as error:
                raise TimeoutError("Desktop inherited the MCP output pipe") from error
            check(not survivor.call("player_launch")["started"], "Lost player on disconnect")
            survivor.call("player_state")
    print("PASS desktop survives launcher exit without inheriting MCP pipes", flush=True)

    if plugins:
        fresh = base / "dev.openplayer.gpui-smoke-install" / "storage"
        fresh.mkdir(parents=True)
        (fresh / "control.json").write_text('{"enabled":true}', encoding="utf-8")
        isolated = dict(env, OPENPLAYER_WINDOWS_SMOKE_PROFILE="install")
        with desktop(app, isolated), client(server, isolated, fresh) as mcp:
            wait_for("Package tools unavailable", lambda: "plugin_install" in mcp.tools())
            mcp.call("plugin_catalog", denied=True, source="unconfigured/example")
            mcp.call("plugin_catalog", denied=True, path=str(fresh / "control.json"))
            bad = fresh / "invalid.opplugin"
            bad.write_bytes(b"invalid archive")
            mcp.call("plugin_install", denied=True, path=str(bad), id="dev.invalid")
            package = str(packages / "media-library.opplugin")
            entry = mcp.call("plugin_catalog", path=package)["plugins"][0]
            check(entry["id"] == "dev.openplayer.media.library" and entry["installed"] is None,
                  "Unexpected package metadata")
            mcp.call("plugin_install", denied=True, path=package, id="dev.invalid")
            mcp.call("plugin_install", denied=True, path=package, id=entry["id"], version="1.0.1-invalid")
            mcp.call("plugin_install", denied=True,path=package,id=entry["id"],version=entry["version"])
            mcp.changed.clear()
            result = mcp.call("plugin_install", acceptRisk=True,path=package, id=entry["id"],
                              version=entry["version"])
            check(result["enabled"] and result["id"] == entry["id"], "Wrong installed state")
            check(mcp.changed.wait(8), "No tool list notification after enabling a plugin")
            check("plugin_media_library_scan" in mcp.tools(), "Tool list did not refresh")
            mcp.call("plugin_install", denied=True, path=package, id=entry["id"])
            other = str(packages / "capture-tools.opplugin")
            capture = mcp.call("plugin_catalog", path=other)["plugins"][0]
            check(not mcp.call("plugin_install", path=other, id=capture["id"], acceptRisk=True, version=capture["version"], enable=False)["enabled"],
                  "Installation ignored enable=False")
        with desktop(app, isolated), client(server, isolated, fresh) as mcp:
            wait_for("Installed tool lost after restart", lambda: "plugin_media_library_scan" in mcp.tools())
            check(len(mcp.call("plugin_list")["installed"]) == 2, "Packages missing after restart")
        print("PASS plugin inspection, install, default enable, explicit disable, persistence and invalid package rejection", flush=True)

    media = base / "media"
    fixture(media)
    outside = base / "other.mp4"
    outside.write_bytes((media / "second.mp4").read_bytes())
    # Match std::fs::canonicalize on Windows, including its extended path prefix.
    root = _getfinalpathname(str(media))
    policy = {"enabled": True}
    if plugins:
        profile = base / "dev.openplayer.gpui-smoke-plugins" / "storage"
        env["OPENPLAYER_WINDOWS_SMOKE_PROFILE"] = "plugins"
        profile.parent.mkdir()
        prepared = subprocess.run([helper, packages, profile], env=env, check=True,
                                  stdout=subprocess.PIPE, timeout=90)
        check(len(json.loads(prepared.stdout)) == 10, "Incomplete plugin fixture")
        check((profile / "captures").is_dir(), "Update the smoke fixture to isolate capture output")
    (profile / "control.json").write_text(json.dumps(policy), encoding="utf-8")
    mismatched = dict(env, OPENPLAYER_WINDOWS_SMOKE_PROFILE="different")
    with client(server, mismatched, profile) as wrong:
        error = wrong.call("player_launch", denied=True)
        check("exited" in error and not any((profile / "ai-sessions").glob("*.json")),
              "Mismatched profile opened a desktop or timed out")
    print("PASS rejected mismatched profile and detected early exit", flush=True)

    # A registered harness inherits no environment from the test launcher.
    with client(server, external, profile) as mcp:
        definitions = mcp.rpc("tools/list")["tools"]
        cached = {tool["name"] for tool in definitions}
        check(len(cached) == len(definitions), "Duplicate cached tool")
        for tool in definitions:
            if tool["name"] not in ("player_launch", "player_instances"):
                check("instanceId" in tool["inputSchema"]["properties"], "Target missing from schema")
        check({"player_launch", "player_instances", "player_state", "player_close", "playback",
               "queue_open", "plugin_call", "plugin_list", "player_monitor", "player_diagnostics"}
              <= cached, "Offline core tools missing")
        check(not mcp.call("player_instances")["instances"], "Discovery opened a player")
        mcp.call("player_launch", denied=True, newInstance="true")
        mcp.call("player_launch", denied=True, path="other.exe")
        mcp.call("player_state", denied=True)
        check(not any((profile / "ai-sessions").glob("*.json")), "Discovery or invalid call launched desktop")
        stale = {"name": os.urandom(32).hex(), "secret": os.urandom(32).hex()}
        directory = profile / "ai-sessions"
        directory.mkdir(exist_ok=True)
        abandoned = directory / (os.urandom(16).hex() + ".json")
        abandoned.write_text(json.dumps(stale), encoding="utf-8")
        check(mcp.tools() == cached and not abandoned.exists(), "Stale IPC session not reclaimed")
        mcp.changed.clear()
        with client(server, external, profile) as other, launched_desktop(mcp, other):
            check(mcp.changed.wait(8), "No tool notification on startup")
            exercise(mcp, root, _getfinalpathname(str(outside)), profile / "captures" if plugins else None)
            if plugins:
                exercise_plugins(mcp, root)
        check(mcp.tools() == cached, "Core tools disappeared or plugin tools leaked after shutdown")
        exercise_instances(mcp, root)
        print("PASS concurrent launch, reuse, playback and shutdown", flush=True)
        mcp.changed.clear()
        with desktop(app, env):
            check(mcp.changed.wait(8), "No tool notification on restart")
            check("player_state" in mcp.tools(), "Tool list did not recover on the original connection")
            mcp.call("player_state")
        (profile / "control.json").write_text('{"enabled":false}', encoding="utf-8")
        check(not mcp.tools(), "Revoked launch remained available")
        mcp.call("player_launch", denied=True)
        print("PASS stdio session survived desktop restart and revocation", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/release")
    parser.add_argument("--queue", action="store_true",
                        help="Only test queue actions and private playback. Requires --example package-profile.")
    parser.add_argument("--bridge", type=Path, help="Use a previous openplayer-mcp.exe for --queue")
    parser.add_argument("--host-exit", action="store_true",
                        help="Only test Windows client exit and reconnect. Requires a desktop with Explorer.")
    parser.add_argument("--plugins", action="store_true",
                        help="Use the local SDK 3 bundle and prepare_plugin_fixture.exe")
    parser.add_argument("--packages", type=Path, default=ROOT.parent / "openplayer-plugins/native/target/packages-v3",
                        help="Trusted SDK 3 package directory with the current media library")
    parser.add_argument("--helper", type=Path, help="Path to prepare_plugin_fixture.exe")
    options = parser.parse_args()
    check(os.name == "nt", "This smoke test requires Windows")
    if options.host_exit:
        exercise_host_exit(options.bin_dir.resolve())
        raise SystemExit
    with TemporaryDirectory(prefix="openplayer-control-", dir=ROOT / "target") as directory:
        binaries = options.bin_dir.resolve()
        if options.queue:
            exercise_queue(binaries, Path(directory).resolve(), options.bridge)
            raise SystemExit
        helper = options.helper or binaries / "examples/prepare_plugin_fixture.exe"
        run(binaries, Path(directory).resolve(), options.plugins, options.packages.resolve(), helper.resolve())
