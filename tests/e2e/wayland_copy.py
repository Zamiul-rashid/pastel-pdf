"""Driver for tests/e2e/wayland-copy.sh: runs inside a private D-Bus session next to a headless
GNOME Shell. Opens Pastel on Wayland, presses Ctrl+A and Ctrl+C through Mutter's RemoteDesktop
API (as a user would), then reads the Wayland clipboard back through the compositor, the way
any other app would paste it.

    python3 wayland_copy.py WORKDIR PASTEL PDF EXPECTED
Exit 0 if the clipboard holds text containing EXPECTED, 1 otherwise.
"""
import os
import subprocess
import sys
import time

import gi

gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib  # noqa: E402

work, pastel, pdf, expected = sys.argv[1:5]
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
RD = "org.gnome.Mutter.RemoteDesktop"
SI = RD + ".Session"


def call(path, iface, method, args=None):
    return bus.call_sync(RD, path, iface, method, args, None, 0, 5000, None)


for _ in range(300):  # wait for the compositor and its Wayland socket
    names = bus.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                          "ListNames", None, None, 0, 2000, None).unpack()[0]
    if RD in names and os.path.exists(os.path.join(os.environ["XDG_RUNTIME_DIR"], "wayland-0")):
        break
    time.sleep(0.1)
else:
    sys.exit("headless gnome-shell did not start (see shell.log)")

sess = call("/org/gnome/Mutter/RemoteDesktop", RD, "CreateSession").unpack()[0]
call(sess, SI, "EnableClipboard", GLib.Variant("(a{sv})", ({},)))
call(sess, SI, "Start")


def key(code, down):
    call(sess, SI, "NotifyKeyboardKeycode", GLib.Variant("(ub)", (code, down)))


def press(*codes):
    for c in codes:
        key(c, True)
    time.sleep(0.05)
    for c in reversed(codes):
        key(c, False)
    time.sleep(0.8)


SHIFT, ESC, CTRL, A, C = 42, 1, 29, 30, 46  # evdev key codes
press(SHIFT)  # Mutter adds the session's virtual keyboard on its first key
press(ESC)  # GNOME Shell starts in the overview, where a new window gets no keyboard focus

env = dict(os.environ, WAYLAND_DISPLAY="wayland-0",
           XDG_DATA_HOME=os.path.join(work, "data"), XDG_CONFIG_HOME=os.path.join(work, "config"))
env.pop("DISPLAY", None)  # Wayland only: no X11 fallback
app = subprocess.Popen([pastel, pdf], env=env, stdout=subprocess.DEVNULL,
                       stderr=open(os.path.join(work, "pastel.log"), "w"))
try:
    time.sleep(6)  # window up, focused, page drawn
    press(CTRL, A)
    press(CTRL, C)
    text, err = "", ""
    for _ in range(30):
        try:
            r, fds = bus.call_with_unix_fd_list_sync(
                RD, sess, SI, "SelectionRead", GLib.Variant("(s)", ("text/plain;charset=utf-8",)),
                None, 0, 5000, None, None)
            with os.fdopen(fds.get(r.unpack()[0]), "rb") as f:
                text = f.read().decode("utf-8", "replace")
            if text:
                break
        except GLib.Error as e:
            err = e.message
        time.sleep(0.2)
finally:
    app.terminate()
    app.wait(10)
    call(sess, SI, "Stop")

if expected in text:
    print(f"ok: the Wayland clipboard has {len(text)} characters, including {expected!r}")
    sys.exit(0)
print(f"FAIL: clipboard {text[:300]!r} {err}".rstrip())
sys.exit(1)
