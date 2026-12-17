"""Windows smoke test for recovery of the four-channel IPTV workflow.

Build openplayer-desktop, openplayer-mcp and the prepare_plugin_fixture example.
Pass --helper if the example lives outside target/release/examples.
Stage the ten trusted local plugin archives before running this script. Requires
an interactive desktop, FFmpeg and the pinned libmpv runtime. Uses no user data.
"""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
from tempfile import TemporaryDirectory
from threading import Event, Lock, Thread
from types import SimpleNamespace

control = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("test-control.py"))))
ROOT = control.ROOT
check = control.check
NAME = "Four channels"
CHANNELS = ["News", "Sports", "Music", "Weather"]
SEARCH = "plugin_iptv_search_many"
OPEN = "plugin_multi_stream_wall_open"
FOCUS = "plugin_multi_stream_wall_focus"


@contextmanager
def station():
    # Decode a real video and a silent audio track without changing device volume.
    video = subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=size=160x90:rate=10", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo",
        "-t", "30", "-c:v", "mpeg2video", "-c:a", "mp2", "-f", "mpegts", "pipe:1"
    ], timeout=45)
    requests = []
    lock = Lock()
    incomplete = Event()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def do_GET(self):
            if self.path == "/channels.m3u":
                body = playlist.replace(b"tile-2.ts", b"replacement.ts") if incomplete.is_set() else playlist
                mime = "audio/x-mpegurl"
            elif self.path in paths:
                body, mime = video, "video/mp2t"
            else:
                self.send_error(404)
                return
            with lock:
                requests.append(self.path)
            self.send_response(200)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            try:
                self.wfile.write(body)
            except ConnectionError:
                pass  # libmpv may close an initial probe or stop playback.

    def snapshot():
        with lock:
            return requests.copy()

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as http:
        port = http.server_port
        paths = [f"/tile-{i}.ts" for i in range(4)]
        # Deliberately shuffle the playlist to check query ordering.
        playlist = ("#EXTM3U\n" + "".join(
            f"#EXTINF:-1,{CHANNELS[i]}\nhttp://127.0.0.1:{port}{paths[i]}\n"
            for i in (2, 0, 3, 1)
        )).encode()
        thread = Thread(target=http.serve_forever, daemon=True)
        thread.start()
        try:
            yield port, set(paths), snapshot, incomplete
        finally:
            http.shutdown()
            thread.join(timeout=5)


def wait_status(mcp, expected):
    def poll():
        plans = mcp.call("automation", action="list", args={})["plans"]
        check(len(plans) == 1 and plans[0]["name"] == NAME, "Unexpected saved plan")
        plan = plans[0]
        if plan["status"] == expected:
            return plan
        check(plan["status"] in ("scheduled", "running"), f"Unexpected plan status {plan}")
        return None

    return control.wait_for(f"Plan did not reach {expected}", poll, timeout=35)


def check_order(mcp):
    streams = mcp.call(SEARCH, queries=CHANNELS)["streams"]
    check(len(set(streams)) == 4 and all("://" not in s for s in streams),
          "Expected four opaque stream handles")
    for i, channel in enumerate(CHANNELS):
        single = mcp.call("plugin_iptv_search", query=channel, limit=1)
        check(single["streams"] == [streams[i]], "IPTV results were not in query order")


def run(options, base):
    profile = base / "dev.openplayer.gpui-smoke-automation" / "storage"
    profile.parent.mkdir()
    env = dict(os.environ, APPDATA=str(base), LOCALAPPDATA=str(base), USERPROFILE=str(base),
               HOME=str(base), OPENPLAYER_WINDOWS_SMOKE_PROFILE="automation",
               NO_PROXY="localhost,127.0.0.1", no_proxy="localhost,127.0.0.1")
    env["PATH"] = str(ROOT / "vendor/native/mpv/windows-x64") + os.pathsep + env["PATH"]
    # Avoid locking the desktop release binaries during incremental builds.
    app, server = [Path(shutil.copy2(options.bin_dir / f"openplayer-{part}.exe", base))
                   for part in ("desktop", "mcp")]

    def prepare(mode):
        return subprocess.check_output(
            [options.helper, options.packages, profile, mode], env=env, timeout=90
        )

    @contextmanager
    def session():
        with control.desktop(app, env), control.client(server, env, profile) as mcp:
            control.wait_for("Missing IPTV provider", lambda: SEARCH in mcp.tools())
            check("automation" in mcp.tools(), "Workflow API unavailable")
            yield mcp

    with station() as (port, paths, snapshot, incomplete):
        approvals = json.loads(prepare(f"--automation-port={port}"))
        policy = {"enabled": True, "scopes": [], "roots": [], "plugins": approvals}
        (profile / "control.json").write_text(json.dumps(policy), encoding="utf-8")
        with session() as mcp:
            check(OPEN not in mcp.tools(), "Disabled provider is visible")
            wait_status(mcp, "idle")
            mcp.call(SEARCH, denied=True, queries=[CHANNELS[0], "No such channel"])
            check_order(mcp)
            reads = snapshot().count("/channels.m3u")
            mcp.call("automation", action="run", args={"name": NAME})
            paused = wait_status(mcp, "failed")
            check(paused["step"] == 1 and paused["reason"] == "dispatch",
                  f"Expected a wall dispatch failure after channel lookup, got {paused}")
            check(not paths.intersection(snapshot()), "Disabled wall started a stream")
            check(snapshot().count("/channels.m3u") == reads + 1, "Expected one workflow lookup")
            print("PASS missing channel rejected, disabled wall stopped the workflow at step 1",
                  flush=True)

        prepare("--enable-wall")
        with session() as mcp:
            check({OPEN, FOCUS} <= mcp.tools(), "Re-enabled wall was not listed")
            check(wait_status(mcp, "failed")["step"] == 1, "Lost the dispatch checkpoint")
            incomplete.set()
            mcp.call("automation", action="resume", args={"name": NAME})
            interrupted = wait_status(mcp, "failed")
            check(interrupted["step"] == 1, "Wrong checkpoint for missing stream reference")
            check(not paths.intersection(snapshot()), "Partially recovered wall started playback")
            check(mcp.call("player_state")["wall"] is None, "Missing source opened a partial wall")
            incomplete.clear()
            reads = snapshot().count("/channels.m3u")
            mcp.call("automation", action="resume", args={"name": NAME})
            done = wait_status(mcp, "completed")
            check(done["step"] == done["total"] == 3, "Incomplete workflow")
            control.wait_for("Not all four streams started", lambda: paths.issubset(snapshot()))
            check(snapshot().count("/channels.m3u") == reads + 1, "Expected one playlist refresh")
            state = mcp.call("player_state")
            wall = state["wall"]
            check(wall["count"] == 4 and wall["columns"] == wall["rows"] == 2
                  and wall["audioIndex"] == 2, f"Incorrect wall state {wall}")
            mcp.call(FOCUS, denied=True, audioIndex=4)
            check(mcp.call(FOCUS, audioIndex=0)["ok"], "Could not switch back to the first tile")
            check(mcp.call("player_state")["wall"]["audioIndex"] == 0, "Wrong audible tile")
            mcp.call("automation", action="delete", args={"name": NAME})
            check(not mcp.call("automation", action="list", args={})["plans"], "Plan remains")
            print("PASS restart, missing source, resume, four local videos, 2x2 grid, focus and deletion",
                  flush=True)
            # A manual plan cannot register a system job even if the confirmation
            # check regresses. The desktop must discard both supplied flags.
            proposal = {"name": "Review required", "schedule": {"kind": "manual"},
                        "confirmed": True, "wake": True,
                        "steps": [{"tool": "player_state", "arguments": {}}]}
            review = mcp.call("automation", action="save", args=proposal)
            check(review["status"] == "pendingConfirmation", "Remote save bypassed review")
            for action in ("confirm", "wake", "run"):
                mcp.call("automation", denied=True, action=action, args={"name": proposal["name"]})
            check(not mcp.call("automation", action="list", args={})["plans"],
                  "Unapproved plan was persisted")
            print("PASS remote save cannot force approval or system launch", flush=True)

        with session() as mcp:
            channel = mcp.call(SEARCH, queries=[CHANNELS[0]])["streams"][0]
            mcp.call("plugin_network_stream_open", denied=True, url="file:///not-a-stream")
            result = mcp.call("plugin_network_stream_open", url=channel)
            check(result["status"] == "accepted", "Stream request not accepted")
            mcp.state(lambda s: s["loaded"] and s["position"] > 0,
                      "The selected test channel did not play")
            print("PASS network stream playback from an IPTV handle", flush=True)

    with station() as (port, paths, snapshot, _):
        isolated = base / "offline"
        profile = isolated / "dev.openplayer.gpui-smoke-automation" / "storage"
        profile.parent.mkdir(parents=True)
        env.update(APPDATA=str(isolated), LOCALAPPDATA=str(isolated))
        approvals = json.loads(prepare(f"--scheduled-port={port}"))
        policy = {"enabled": False, "plugins": approvals}
        (profile / "control.json").write_text(json.dumps(policy), encoding="utf-8")
        with control.desktop(app, env):
            control.wait_for("Scheduled wall did not start without an assistant",
                             lambda: paths.issubset(snapshot()))
            check(not (profile / "ai-session.json").exists(), "Unexpected AI service")
            print("PASS scheduled four-channel playback with AI off and no client", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/release")
    helper = ROOT / "target/release/examples/prepare_plugin_fixture.exe"
    parser.add_argument("--helper", type=Path,
                        default=helper if helper.exists() else ROOT / "target/prepare_plugin_fixture.exe")
    parser.add_argument("--packages", type=Path,
                        default=ROOT.parent / "openplayer-plugins/native/target/openplayer-3.0.0")
    args = parser.parse_args()
    check(os.name == "nt", "Windows smoke test only")
    with TemporaryDirectory(prefix="openplayer-automation-", dir=ROOT / "target") as folder:
        run(args, Path(folder).resolve())
