"""Exercise real desktop windows and the MCP bridge in a throwaway profile."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import uuid
import zipfile


def run(executable, packages, profile, suffix):
    config = profile / "control.json"
    profile.mkdir()
    config.write_text('{"enabled":true}')
    process = subprocess.Popen([executable, "--profile", profile], stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, text=True, encoding="utf8",
                               env=dict(os.environ, OPENPLAYER_WINDOWS_SMOKE_PROFILE=suffix))
    process.stdin.write(json.dumps(dict(jsonrpc="2.0", id=0, method="initialize", params={})) + "\n")
    process.stdin.write(json.dumps(dict(jsonrpc="2.0", method="notifications/initialized")) + "\n")
    counter = 0
    instances = []

    def call(name, /, **args):
        nonlocal counter
        counter += 1
        request = dict(jsonrpc="2.0", id=counter, method="tools/call", params=dict(name=name, arguments=args))
        process.stdin.write(json.dumps(request) + "\n")
        process.stdin.flush()
        for line in process.stdout:
            message = json.loads(line)
            if message.get("id") != counter:
                continue
            response = message["result"]
            if response.get("isError"):
                raise RuntimeError(name, response["content"][0]["text"])
            return response["structuredContent"]
        raise RuntimeError("MCP connection closed")

    try:
        launch = call("player_launch", window=dict(width=930, height=605))
        first = launch["instanceId"]
        instances.append(first)
        assert "windowError" not in launch, launch
        print("Launched", launch, flush=True)
        assert call("display_list")["displays"]
        time.sleep(.5)
        state = call("window_get")
        print("Initial", state, flush=True)
        assert not state["layout"]["enabled"]
        assert abs(state["bounds"]["width"] - 930) <= 2
        assert call("window_layout", enabled=True)["enabled"]
        call("window_set", width=890, height=532, x=120, y=110)
        time.sleep(.5)
        state = call("window_get")
        assert abs(state["bounds"]["width"] - 890) <= 2 and not state["layout"].get("saved"), state
        first_width = state["bounds"]["width"]
        if os.environ.get("LAYOUT_WAIT"):
            print("Move the empty window to test layout memory", flush=True)
            time.sleep(float(os.environ["LAYOUT_WAIT"]))
            moved = call("window_get")
            print("Manual change", moved, flush=True)
            assert moved["layout"]["saved"], moved
            time.sleep(1)
            call("player_close", instanceId=first)
            instances.remove(first)
            time.sleep(1)
            first = call("player_launch")["instanceId"]
            instances.append(first)
            time.sleep(.6)
            restored = call("window_get")
            first_width = restored["bounds"]["width"]
            print("Restored", restored, flush=True)
            assert all(abs(moved["bounds"][k] - restored["bounds"][k]) <= 2 for k in moved["bounds"])
        call("window_layout", enabled=False, reset=True)
        if os.environ.get("OPENPLAYER_TEST_MARKET"):
            page = call("plugin_catalog", testing=True)
            assert len(page["plugins"]) == 17, page
            target = "dev.openplayer.theme.midnight.blue"
            item = call("plugin_catalog", testing=True, id=target)["plugins"][0]
            assert not item["requiresRiskAcceptance"]
            assert call("plugin_catalog", open=True, id=target)["opened"]
            assert call("plugin_install", testing=True, id=target, version=item["version"])["enabled"]
            print("Signed testing catalog and installation OK", flush=True)
        for package in sorted(packages.glob("theme-*.opplugin")):
            with zipfile.ZipFile(package) as archive:
                manifest = json.loads(archive.read("plugin.opplugin.json"))
            args = dict(id=manifest["id"], version=manifest["version"], path=str(package))
            if os.environ.get("OPENPLAYER_TEST_MARKET"):
                if args["id"] == target:
                    continue
                assert call("plugin_catalog", path=str(package))["plugins"][0]["requiresRiskAcceptance"]
                try:
                    call("plugin_install", **args)
                except RuntimeError as error:
                    assert "acceptRisk" in str(error), error
                else:
                    raise AssertionError("Local plugin installed without risk acceptance")
            call("plugin_install", acceptRisk=True, **args)
            print("Installed", manifest["id"], flush=True)
        info = call("theme_list")
        assert len(info["themes"]) >= 8, info["themes"]
        name = "dev.openplayer.theme.midnight.blue"
        pack = "dev.openplayer.theme.rounded"
        choice = call("theme_apply", selected=name, icons=pack, accent="#5ed2af")["choice"]
        assert choice["selected"] == name and choice["icons"] == pack, choice
        call("theme_design", action="create", base=name, name="Smoke test", author="QA")
        call("theme_design", action="edit", controls=dict(radius=12), colors=dict(text="#091323"))
        assert call("theme_design", action="repair")["contrast"] >= 4.5
        assert call("theme_design", action="preview")["preview"]
        with tempfile.TemporaryDirectory() as folder:
            icon = Path(folder) / "play.svg"
            edit = dict(action="edit", icon=dict(key="play", path=str(icon)))
            for src in (b"not svg", b"<html/>", b"<svg><script/></svg>", b" " * (512 * 1024 + 1)):
                icon.write_bytes(src)
                try:
                    call("theme_design", **edit)
                except RuntimeError:
                    continue
                raise AssertionError("Rejected artwork was accepted")
            icon.write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">'
                            '<path d="M4 2L22 12L4 22Z"/></svg>')
            assert call("theme_design", **edit)["theme"]["icons"]["play"].endswith(".svg")
            print("SVG validation passed", flush=True)
            path = Path(folder) / "bundle.opplugin"
            call("theme_design", action="export", path=str(path))
            assert path.is_file()
            with zipfile.ZipFile(path) as package:
                assert set(package.namelist()) == {"plugin.opplugin.json", "plugin.optheme"}
            call("theme_design", action="cancel")
            assert not call("theme_list")["preview"]
            call("theme_design", action="import", path=str(path))
            result = call("theme_design", action="save")
            assert result["saved"]
            assert call("theme_list")["choice"]["selected"] == result["details"]["id"]
        print("Installed, previewed, exported and reimported a personal theme", flush=True)
        second = call("player_launch", newInstance=True, window=dict(width=785, height=555))["instanceId"]
        instances.append(second)
        time.sleep(.6)
        assert first != second
        for instance, width in [(first, first_width), (second, 785)]:
            state = call("window_get", instanceId=instance)
            assert abs(state["bounds"]["width"] - width) <= 2, state
        print("Separate window targets OK", flush=True)
        if os.environ.get("SMOKE_VIDEO"):
            call("queue_open", instanceId=first, paths=[str(Path(os.environ["SMOKE_VIDEO"]).resolve())])
            for _ in range(40):
                state = call("player_state", instanceId=first)
                if state["loaded"] and state["playing"] and state["position"] > 1:
                    break
                time.sleep(.25)
            else:
                raise AssertionError("Playback did not start")
            bounds = call("window_get", instanceId=first)["bounds"]
            print("Playback", state["position"], bounds, flush=True)
            assert not call("player_state", instanceId=second)["loaded"]
        call("theme_design", instanceId=first, action="open")
        time.sleep(float(os.environ.get("DESIGNER_WAIT", "1.5")))
        assert call("theme_list", instanceId=first)["themes"]
        print("Visual designer opened and desktop responsive", flush=True)
    finally:
        for instance in reversed(instances):
            try:
                call("player_close", instanceId=instance)
            except RuntimeError as error:
                print(error)
        process.stdin.close()
        process.wait(timeout=15)
        config.unlink(missing_ok=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="dev.openplayer.gpui-smoke-", dir=os.environ["APPDATA"],
                                     ignore_cleanup_errors=True) as folder:
        root = Path(folder)
        run(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(), root / "storage",
            root.name.removeprefix("dev.openplayer.gpui-smoke-"))
