#!/usr/bin/env python3
"""Drive zmk-keymap-studio on a private Xvfb display, for automated checks.

Nothing here touches the user's real desktop: the app runs on its own X
server (Xvfb) with Mesa's software Vulkan driver, input is synthesised with
XTEST, and screenshots are read from Xvfb's framebuffer file.

    python3 scripts/xharness.py start <keymap|-> [--display :99] [--size 1600x1000]
                                      ("-": no keymap, as when started from a launcher)
    python3 scripts/xharness.py shot out.png
    python3 scripts/xharness.py click X Y
    python3 scripts/xharness.py key ctrl+shift+t     (xdotool-style names)
    python3 scripts/xharness.py type "ent"
    python3 scripts/xharness.py stop

State (pids, display) lives in $XHARNESS_DIR (default /tmp/xharness-$USER).
"""

import ctypes
import json
import os
import signal
import struct
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
STATE_DIR = os.environ.get("XHARNESS_DIR", f"/tmp/xharness-{os.environ.get('USER', 'user')}")
STATE = os.path.join(STATE_DIR, "state.json")


def load_state():
    with open(STATE) as f:
        return json.load(f)


def save_state(state):
    os.makedirs(STATE_DIR, exist_ok=True)
    with open(STATE, "w") as f:
        json.dump(state, f)


# --- X11 / XTEST via ctypes -------------------------------------------------

def x11(display):
    xlib = ctypes.cdll.LoadLibrary("libX11.so.6")
    xtst = ctypes.cdll.LoadLibrary("libXtst.so.6")
    xlib.XOpenDisplay.restype = ctypes.c_void_p
    xlib.XOpenDisplay.argtypes = [ctypes.c_char_p]
    xlib.XStringToKeysym.restype = ctypes.c_ulong
    xlib.XStringToKeysym.argtypes = [ctypes.c_char_p]
    xlib.XKeysymToKeycode.restype = ctypes.c_ubyte
    xlib.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    xlib.XFlush.argtypes = [ctypes.c_void_p]
    xlib.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
    xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
    xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
    dpy = xlib.XOpenDisplay(display.encode())
    if not dpy:
        sys.exit(f"cannot open X display {display}")
    return xlib, xtst, dpy


KEY_ALIASES = {
    "ctrl": "Control_L", "control": "Control_L", "shift": "Shift_L", "alt": "Alt_L",
    "super": "Super_L", "enter": "Return", "return": "Return", "esc": "Escape",
    "escape": "Escape", "up": "Up", "down": "Down", "left": "Left", "right": "Right",
    "tab": "Tab", "backspace": "BackSpace", "space": "space", "delete": "Delete",
    "-": "minus", "=": "equal", "[": "bracketleft", "]": "bracketright", ";": "semicolon",
    "'": "apostrophe", ",": "comma", ".": "period", "/": "slash", "\\": "backslash", "`": "grave",
    " ": "space",
}


def keysym_name(name):
    return KEY_ALIASES.get(name.lower(), KEY_ALIASES.get(name, name))


def press_combo(display, combo, delay=0.03):
    xlib, xtst, dpy = x11(display)
    parts = combo.split("+") if combo != "+" else ["+"]
    codes = []
    for p in parts:
        sym = xlib.XStringToKeysym(keysym_name(p).encode())
        code = xlib.XKeysymToKeycode(dpy, sym)
        if not code:
            sys.exit(f"no keycode for {p!r}")
        codes.append(code)
    for c in codes:
        xtst.XTestFakeKeyEvent(dpy, c, 1, 0)
        xlib.XSync(dpy, 0)
        time.sleep(delay)
    for c in reversed(codes):
        xtst.XTestFakeKeyEvent(dpy, c, 0, 0)
        xlib.XSync(dpy, 0)
        time.sleep(delay)


def click(display, x, y):
    xlib, xtst, dpy = x11(display)
    xtst.XTestFakeMotionEvent(dpy, -1, int(x), int(y), 0)
    xlib.XSync(dpy, 0)
    time.sleep(0.05)
    xtst.XTestFakeButtonEvent(dpy, 1, 1, 0)
    xlib.XSync(dpy, 0)
    time.sleep(0.05)
    xtst.XTestFakeButtonEvent(dpy, 1, 0, 0)
    xlib.XSync(dpy, 0)


# --- screenshots from the Xvfb framebuffer (XWD format) ----------------------

def screenshot(fbdir, out):
    from PIL import Image
    path = os.path.join(fbdir, "Xvfb_screen0")
    with open(path, "rb") as f:
        data = f.read()
    (header_size, _version, _fmt, _depth, width, height, _xoff, _byte_order, _unit,
     _bit_order, _pad, bits_per_pixel, bytes_per_line, _visual_class, _red, _green,
     _blue, _bprgb, ncolors, _entries, _ww, _wh, _wx, _wy, _bw) = struct.unpack(">25I", data[:100])
    offset = header_size + ncolors * 12
    if bits_per_pixel != 32:
        sys.exit(f"unexpected bpp {bits_per_pixel}")
    raw = data[offset:offset + bytes_per_line * height]
    img = Image.frombuffer("RGBX", (width, height), raw, "raw", "BGRX", bytes_per_line, 1).convert("RGB")
    img.save(out)
    print(out)


# --- commands ---------------------------------------------------------------

def cmd_start(args):
    keymap = args[0]
    display = ":99"
    size = "1600x1000"
    rest = args[1:]
    extra = []
    while rest:
        a = rest.pop(0)
        if a == "--display":
            display = rest.pop(0)
        elif a == "--size":
            size = rest.pop(0)
        else:
            extra.append(a)
    fbdir = os.path.join(STATE_DIR, "fb")
    os.makedirs(fbdir, exist_ok=True)
    xvfb = subprocess.Popen(["Xvfb", display, "-screen", "0", f"{size}x24", "-fbdir", fbdir, "-nolisten", "tcp"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(1.0)
    env = dict(os.environ)
    env.pop("WAYLAND_DISPLAY", None)
    env["DISPLAY"] = display
    env["XDG_SESSION_TYPE"] = "x11"
    env["VK_ICD_FILENAMES"] = "/usr/share/vulkan/icd.d/lvp_icd.json"
    env.setdefault("RUST_LOG", "info")
    binary = os.environ.get("STUDIO_BIN", os.path.join(ROOT, "target/debug/zmk-keymap-studio"))
    log = open(os.path.join(STATE_DIR, "app.log"), "w")
    argv = [binary, *([] if keymap == "-" else [keymap]), *extra]
    app = subprocess.Popen(argv, env=env, stdout=log, stderr=subprocess.STDOUT, cwd=ROOT)
    save_state({"display": display, "fbdir": fbdir, "xvfb": xvfb.pid, "app": app.pid, "log": log.name})
    time.sleep(float(os.environ.get("XHARNESS_WAIT", "4")))
    if app.poll() is not None:
        print(open(log.name).read()[-3000:])
        sys.exit(f"app exited with {app.returncode}")
    print(f"started app pid {app.pid} on {display}; log {log.name}")


def cmd_stop(_args):
    try:
        state = load_state()
    except FileNotFoundError:
        return
    for key in ("app", "xvfb"):
        try:
            os.kill(state[key], signal.SIGTERM)
        except ProcessLookupError:
            pass
    os.remove(STATE)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    cmd, args = sys.argv[1], sys.argv[2:]
    if cmd == "start":
        return cmd_start(args)
    if cmd == "stop":
        return cmd_stop(args)
    state = load_state()
    if cmd == "shot":
        screenshot(state["fbdir"], args[0])
    elif cmd == "click":
        click(state["display"], float(args[0]), float(args[1]))
    elif cmd == "key":
        press_combo(state["display"], args[0])
    elif cmd == "type":
        for ch in args[0]:
            press_combo(state["display"], "shift+" + ch.lower() if ch.isupper() else ch)
    elif cmd == "alive":
        try:
            os.kill(state["app"], 0)
            print("alive")
        except ProcessLookupError:
            sys.exit("dead")
    else:
        sys.exit(f"unknown command {cmd}")
    time.sleep(0.3)


if __name__ == "__main__":
    main()
