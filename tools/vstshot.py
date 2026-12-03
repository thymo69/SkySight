# /// script
# requires-python = ">=3.9"
# dependencies = ["pedalboard", "pillow"]
# ///
"""Open a VST3 plugin's native GUI in a real host (pedalboard), screenshot its window, close it.

  uv run --script vstshot.py <plugin.vst3> --out shot.png [--wait 3] [--set name=value ...]
"""
import ctypes, glob, os, sys, threading, time
from ctypes import wintypes

def arg(flag, default=None, multi=False):
    vals = [sys.argv[i + 1] for i, a in enumerate(sys.argv) if a == flag and i + 1 < len(sys.argv)]
    return vals if multi else (vals[0] if vals else default)

path = next((a for i, a in enumerate(sys.argv[1:], 1) if not a.startswith("--")
             and not sys.argv[i - 1].startswith("--")), None)
if not path:
    sys.exit(__doc__)
out = os.path.abspath(arg("--out", "plugin.png"))
wait = float(arg("--wait", "3"))

user32 = ctypes.windll.user32
try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    pass

from pedalboard import load_plugin
from PIL import ImageGrab

if os.path.isdir(path):
    inner = glob.glob(os.path.join(path, "Contents", "x86_64-win", "*.vst3"))
    path = inner[0] if inner else path
pl = load_plugin(path)
for kv in arg("--set", multi=True) or []:
    k, v = kv.split("=", 1)
    setattr(pl, k, float(v))

pid = os.getpid()
EnumProc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

def my_windows():
    found = []
    def cb(hwnd, _):
        p = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(p))
        if p.value == pid and user32.IsWindowVisible(hwnd):
            c = wintypes.RECT()
            user32.GetClientRect(hwnd, ctypes.byref(c))   # client area: no title bar or frame
            pt = wintypes.POINT(0, 0)
            user32.ClientToScreen(hwnd, ctypes.byref(pt))
            w, h = c.right - c.left, c.bottom - c.top
            if w > 100 and h > 100:
                found.append((hwnd, (pt.x, pt.y, pt.x + w, pt.y + h)))
        return True
    user32.EnumWindows(EnumProc(cb), 0)
    return found

result = {"ok": False}
close_event = threading.Event()

def grabber():
    deadline = time.time() + 20
    wins = []
    while time.time() < deadline and not wins:
        time.sleep(0.3)
        wins = my_windows()
    if not wins:
        result["err"] = "no plugin window appeared (plugin may have no GUI)"
        close_event.set(); return
    time.sleep(wait)                      # let the GUI draw
    wins = my_windows() or wins
    hwnd, box = max(wins, key=lambda w: (w[1][2]-w[1][0]) * (w[1][3]-w[1][1]))
    user32.SetForegroundWindow(hwnd)
    time.sleep(0.5)
    img = ImageGrab.grab(bbox=box, all_screens=True)
    img.save(out)
    result.update(ok=True, size=img.size)
    close_event.set()

threading.Thread(target=grabber, daemon=True).start()
pl.show_editor(close_event)
if result["ok"]:
    print(f"wrote {out} {result['size'][0]}x{result['size'][1]}")
else:
    sys.exit("FAIL " + result.get("err", "unknown"))
