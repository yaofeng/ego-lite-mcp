"""Fast screenshot pixel analysis to locate solid-color buttons in offscreen GPUI 2x screenshots."""
import os, shutil, struct, subprocess

SIPS = shutil.which("sips") or "/usr/bin/sips"

def png_to_bmp(png_path, bmp_path):
    if os.path.exists(bmp_path):
        os.remove(bmp_path)
    # Downscale the 1280x800@2x (2560x1600) window to 640x400 so one
    # downscaled pixel is exactly 2 logical points (scale=2.0 in locate()).
    r = subprocess.run([SIPS, "-z", "400", "640", "-s", "format", "bmp", png_path, "--out", bmp_path],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if r.returncode != 0 or not os.path.exists(bmp_path):
        raise RuntimeError("sips bmp conversion failed")
    return bmp_path

class Bmp:
    def __init__(self, path):
        self.d = open(path, "rb").read()
        self.off = struct.unpack_from("<I", self.d, 10)[0]
        self.w, self.h = struct.unpack_from("<ii", self.d, 18)
        self.bpp = struct.unpack_from("<H", self.d, 28)[0]
        self.top_down = self.h < 0
        self.h = abs(self.h)
        self.row = ((self.w * self.bpp + 31) // 32) * 4
        self.bytespp = self.bpp // 8

    def rgb_at(self, x, y):
        yy = y if self.top_down else (self.h - 1 - y)
        o = self.off + yy * self.row + x * self.bytespp
        b, g, r = self.d[o], self.d[o + 1], self.d[o + 2]
        return r, g, b

    def match_rows(self, rgb, tol=10, min_run=100, y0=0, y1=None, step=1):
        """Return list of (y, x_start, run_len) for horizontal runs of target color."""
        t = (rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255
        if y1 is None:
            y1 = self.h
        out = []
        w = self.w
        d = self.d
        for y in range(max(0, y0), min(self.h, y1), step):
            yy = y if self.top_down else (self.h - 1 - y)
            base = self.off + yy * self.row
            run = 0
            start = 0
            for x in range(w):
                o = base + x * self.bytespp
                if (abs(d[o + 2] - t[0]) <= tol and abs(d[o + 1] - t[1]) <= tol and abs(d[o] - t[2]) <= tol):
                    if run == 0:
                        start = x
                    run += 1
                else:
                    if run >= min_run:
                        out.append((y, start, run))
                    run = 0
            if run >= min_run:
                out.append((y, start, run))
        return out

    def components(self, rgb, tol=10, min_run=100, min_height=16, y0=0, y1=None, step=1):
        rows = self.match_rows(rgb, tol=tol, min_run=min_run, y0=y0, y1=y1, step=step)
        comps = []
        cur = None
        for y, xs, rl in rows:
            # Solid-color buttons can render as a few horizontal strips with
            # 6-7px gaps between text baseline rows; merge those into one
            # component so button hit targets stay whole.
            if cur is not None and y - cur["y1"] <= 8:
                cur["y1"] = y
                cur["x0"] = min(cur["x0"], xs)
                cur["x1"] = max(cur["x1"], xs + rl)
            else:
                if cur is not None:
                    comps.append(cur)
                cur = {"y0": y, "y1": y, "x0": xs, "x1": xs + rl}
        if cur is not None:
            comps.append(cur)
        out = []
        for c in comps:
            if c["y1"] - c["y0"] + 1 >= min_height:
                c["w"] = c["x1"] - c["x0"]
                c["h"] = c["y1"] - c["y0"] + 1
                out.append(c)
        return out

def locate(h, shot_png, bmp_path, rgb, tol=10, min_run=200, min_height=20, y0=0, y1=None, scale=2.0, pick="first"):
    """Take screenshot via harness, locate solid-color components in the downscaled 640x400 image.
    y0/y1/min_run/min_height are in 640x400 pixels; returned x,y are logical window coordinates (1280x800)."""
    h.shot(shot_png)
    png_to_bmp(shot_png, bmp_path)
    b = Bmp(bmp_path)
    comps = b.components(rgb, tol=tol, min_run=min_run, min_height=min_height, y0=y0, y1=y1)
    if not comps:
        return None, None, comps, b
    comps.sort(key=lambda c: (c["y0"], c["x0"]))
    c = comps[-1] if pick == "last" else comps[0]
    # 640x400 downscaled image -> 1280x800 logical points (factor 2).
    lx = (c["x0"] + c["x1"]) / 2.0 * scale
    ly = (c["y0"] + c["y1"]) / 2.0 * scale
    return (lx, ly), c, comps, b
