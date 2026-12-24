#!/usr/bin/env python3
"""Log every CLIPBOARD owner change on X11/XWayland, with the owner's name.
Needs no focus and changes nothing. Ctrl+C to stop."""
import ctypes, ctypes.util, time
X = ctypes.CDLL(ctypes.util.find_library("X11")); XF = ctypes.CDLL(ctypes.util.find_library("Xfixes"))
X.XOpenDisplay.restype = ctypes.c_void_p; X.XOpenDisplay.argtypes = [ctypes.c_char_p]
X.XInternAtom.restype = ctypes.c_ulong; X.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
X.XDefaultRootWindow.restype = ctypes.c_ulong; X.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
X.XGetSelectionOwner.restype = ctypes.c_ulong; X.XGetSelectionOwner.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
X.XNextEvent.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
X.XFetchName.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_char_p)]
X.XGetWindowProperty.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_long, ctypes.c_long, ctypes.c_int,
    ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_ulong),
    ctypes.POINTER(ctypes.c_ulong), ctypes.POINTER(ctypes.c_void_p)]
try: RES = ctypes.CDLL("libXRes.so.1")
except OSError: RES = None
class Spec(ctypes.Structure): _fields_ = [("client", ctypes.c_ulong), ("mask", ctypes.c_uint)]
class Val(ctypes.Structure): _fields_ = [("spec", Spec), ("length", ctypes.c_long), ("value", ctypes.c_void_p)]
if RES: RES.XResQueryClientIds.argtypes = [ctypes.c_void_p, ctypes.c_long, ctypes.POINTER(Spec), ctypes.POINTER(ctypes.c_long), ctypes.POINTER(ctypes.POINTER(Val))]
def client_pid(w):
    if not RES: return None
    spec = Spec(w, 2); n = ctypes.c_long(); vals = ctypes.POINTER(Val)()
    if RES.XResQueryClientIds(d, 1, ctypes.byref(spec), ctypes.byref(n), ctypes.byref(vals)) != 0: return None
    for i in range(n.value):
        if vals[i].spec.mask & 2 and vals[i].length == 4:
            return ctypes.cast(vals[i].value, ctypes.POINTER(ctypes.c_uint32))[0]
    return None
XF.XFixesQueryExtension.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int)]
XF.XFixesSelectSelectionInput.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong]
d = X.XOpenDisplay(None); assert d, "cannot open DISPLAY"
clip = X.XInternAtom(d, b"CLIPBOARD", 0); pid_atom = X.XInternAtom(d, b"_NET_WM_PID", 0)
root = X.XDefaultRootWindow(d)
ev_base, err = ctypes.c_int(), ctypes.c_int(); XF.XFixesQueryExtension(d, ctypes.byref(ev_base), ctypes.byref(err))
XF.XFixesSelectSelectionInput(d, root, clip, 7)  # set-owner | window-destroy | client-close
def describe(w):
    if not w: return "none (nobody owns it)"
    name = ctypes.c_char_p(); X.XFetchName(d, w, ctypes.byref(name))
    t, f, n, r, data = ctypes.c_ulong(), ctypes.c_int(), ctypes.c_ulong(), ctypes.c_ulong(), ctypes.c_void_p()
    pid = None
    if X.XGetWindowProperty(d, w, pid_atom, 0, 1, 0, 6, ctypes.byref(t), ctypes.byref(f), ctypes.byref(n), ctypes.byref(r), ctypes.byref(data)) == 0 and n.value:
        pid = ctypes.cast(data, ctypes.POINTER(ctypes.c_ulong))[0]
    pid = pid or client_pid(w)
    proc = ""
    if pid:
        try: proc = open(f"/proc/{pid}/cmdline").read().replace('\0',' ').strip()[:60]
        except OSError: pass
    return f"window 0x{w:x} name={name.value!r} pid={pid} {proc}"
print(time.strftime("%H:%M:%S"), "start owner:", describe(X.XGetSelectionOwner(d, clip)), flush=True)
kinds = {0: "set", 1: "owner window destroyed", 2: "owner client closed"}
buf = ctypes.create_string_buffer(192)
while True:
    X.XNextEvent(d, buf)
    etype = ctypes.c_int.from_buffer(buf).value
    if etype == ev_base.value:  # XFixesSelectionNotify; subtype at offset 40 on 64-bit
        sub = ctypes.c_int.from_buffer(buf, 40).value
        owner = X.XGetSelectionOwner(d, clip)
        print(f"{time.time()%100:6.2f}", kinds.get(sub, sub), "->", describe(owner), flush=True)
