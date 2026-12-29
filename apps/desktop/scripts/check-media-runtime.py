"""Verify loaded playback components, independent of any ffmpeg on PATH."""
import ctypes as c
import sys

mpv = c.CDLL(sys.argv[1])
mpv.mpv_create.restype = c.c_void_p
mpv.mpv_get_property_string.restype = c.c_void_p
handle = c.c_void_p(mpv.mpv_create())
if not handle:
    raise SystemExit("mpv_create failed")


def version(key):
    address = c.c_void_p(mpv.mpv_get_property_string(handle, key.encode()))
    if not address:
        raise SystemExit(f"Missing {key}")
    try:
        value = c.string_at(address).decode()
        print(f"{key} = {value}")
        return value
    finally:
        mpv.mpv_free(address)


try:
    if mpv.mpv_set_option_string(handle, b"config", b"no") < 0 or mpv.mpv_initialize(handle) < 0:
        raise SystemExit("Cannot initialize libmpv")
    player = version("mpv-version")
    ffmpeg = version("ffmpeg-version")
    if "v0.42.0" not in player or ffmpeg != "9.1":
        raise SystemExit("Unexpected playback stack, check the pinned runtime and loader paths")
finally:
    mpv.mpv_terminate_destroy(handle)
