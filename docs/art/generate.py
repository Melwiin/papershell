#!/usr/bin/env python3
"""Draws the README graphics.

    python3 docs/art/generate.py

Colours come from crates/core/src/theme.rs, so the pictures match the shell.
Text becomes outlines (no fonts needed to view them). Needs pycairo, PyGObject
with Pango, and the fonts Inter, JetBrains Mono (Nerd Font) and Noto Sans CJK.
"""
import math
import re
from pathlib import Path

import cairo
import gi

gi.require_version("Pango", "1.0")
gi.require_version("PangoCairo", "1.0")
from gi.repository import Pango, PangoCairo  # noqa: E402

HERE = Path(__file__).parent
ROOT = HERE.parent.parent
RS = (ROOT / "crates/core/src/theme.rs").read_text()


def palette(name):
    body = re.search(rf"pub static {name}: Palette = Palette \{{(.*?)\n\}};", RS, re.S).group(1)
    return dict(re.findall(r'(\w+): "(#[0-9a-f]{6})"', body))


THEMES = {"light": palette("PAPER"), "dark": palette("INK")}
SANS, MONO, CJK = "Inter", "JetBrainsMono Nerd Font", "Noto Sans CJK JP"


class Art:
    def __init__(self, ctx, p):
        self.c, self.p = ctx, p

    def col(self, name, a=1.0):
        h = self.p.get(name, name).lstrip("#")
        self.c.set_source_rgba(*(int(h[i : i + 2], 16) / 255 for i in (0, 2, 4)), a)

    def fill(self, x, y, w, h, color, a=1.0):
        self.col(color, a)
        self.c.rectangle(x, y, w, h)
        self.c.fill()

    def line(self, x1, y1, x2, y2, color="line", width=1):
        self.col(color)
        self.c.set_line_width(width)
        o = 0.5 if width == 1 else 0
        self.c.move_to(x1 + (o if x1 == x2 else 0), y1 + (o if y1 == y2 else 0))
        self.c.line_to(x2 + (o if x1 == x2 else 0), y2 + (o if y1 == y2 else 0))
        self.c.stroke()

    def box(self, x, y, w, h, stroke="line", fill=None):
        if fill:
            self.fill(x, y, w, h, fill)
        self.col(stroke)
        self.c.set_line_width(1)
        self.c.rectangle(x + 0.5, y + 0.5, w - 1, h - 1)
        self.c.stroke()

    def layout(self, s, font, size, weight=400, track=0.0, width=None):
        lay = PangoCairo.create_layout(self.c)
        d = Pango.FontDescription.from_string(font)
        d.set_absolute_size(size * Pango.SCALE)
        d.set_weight(Pango.Weight(weight))
        lay.set_font_description(d)
        if track:
            attrs = Pango.AttrList()
            attrs.insert(Pango.attr_letter_spacing_new(int(track * Pango.SCALE)))
            lay.set_attributes(attrs)
        if width:
            lay.set_width(int(width * Pango.SCALE))
            lay.set_spacing(int(size * 0.35 * Pango.SCALE))
        lay.set_text(s, -1)
        return lay

    def text(self, x, y, s, size=13, color="text", font=SANS, weight=400, track=0.0, align="l", width=None, a=1.0):
        """Text with its vertical middle (first line) at y. Returns its width."""
        lay = self.layout(s, font, size, weight, track, width)
        w, _ = lay.get_pixel_size()
        base = lay.get_baseline() / Pango.SCALE
        # Align by the ink, so tracking and side bearings don't shift things.
        ink = lay.get_extents()[0]
        ix, iw = ink.x / Pango.SCALE, ink.width / Pango.SCALE
        x0 = x - (ix + iw if align == "r" else ix + iw / 2 if align == "c" else 0)
        self.col(color, a)
        self.c.move_to(x0, y + size * 0.36 - base)
        PangoCairo.layout_path(self.c, lay)
        self.c.fill()
        return w

    def mono(self, x, y, s, size=10, color="muted", align="l", track=None, weight=400):
        return self.text(x, y, s, size, color, MONO, weight, size * 0.2 if track is None else track, align)

    def glyph(self, cx, cy, g, size=14, color="text"):
        self.text(cx, cy, g, size, color, MONO, align="c")

    def tile(self, x, y, s, g, tint=None, color="text", size=14):
        if tint:
            self.fill(x, y, s, s, tint)
        else:
            self.box(x, y, s, s)
        self.glyph(x + s / 2, y + s / 2, g, size, color)

    def button(self, x, y, w, h, s, solid=False):
        if solid:
            self.fill(x, y, w, h, "solid_bg")
        else:
            self.box(x, y, w, h)
        self.mono(x + w / 2, y + h / 2, s, 9.5, "solid_fg" if solid else "text", "c")

    def segmented(self, x, y, labels, on, h=22, pad=10, size=9):
        """Right edge at x."""
        ws = [self.layout(s, MONO, size, track=size * 0.2).get_pixel_size()[0] + pad * 2 for s in labels]
        x0 = x - sum(ws)
        self.box(x0, y, sum(ws), h)
        cx = x0
        for i, (s, w) in enumerate(zip(labels, ws)):
            if i == on:
                self.fill(cx, y, w, h, "solid_bg")
            elif i and i - 1 != on:
                self.line(cx, y, cx, y + h)
            self.mono(cx + w / 2, y + h / 2, s, size, "solid_fg" if i == on else "muted", "c")
            cx += w
        return x0

    def spark(self, x, y, w, h, color, f, fade=0.14):
        n = 90
        pts = [(x + w * i / (n - 1), y + h - h * max(0.02, min(1, f(i / (n - 1))))) for i in range(n)]
        self.c.move_to(x, y + h)
        for q in pts:
            self.c.line_to(*q)
        self.c.line_to(x + w, y + h)
        self.c.close_path()
        self.col(color, fade)
        self.c.fill()
        self.c.move_to(*pts[0])
        for q in pts[1:]:
            self.c.line_to(*q)
        self.col(color)
        self.c.set_line_width(1.4)
        self.c.stroke()


# ───────────────────────────── Pieces of the shell ─────────────────────────────


def bar(a, x, y, w, h=38, labels="一二三", active=0, occupied=(0, 1), dark=False, compact=False):
    a.fill(x, y, w, h, "bg")
    a.line(x, y + h - 1, x + w, y + h - 1)
    a.glyph(x + 23, y + h / 2, "\uf0f3", 13)
    a.line(x + 46, y, x + 46, y + h)
    x0, x = x, x + 46
    cx = x + 28
    for i, l in enumerate(labels):
        on = i == active
        a.text(cx, y + h / 2, l, 15, "text" if on else "muted", CJK, align="c", a=1 if on or i in occupied else 0.55)
        if on:
            a.fill(cx - 19, y + h - 2, 38, 2, "text")
        cx += 40
    x = x0
    r = x + w
    cells = [(50, "power")]
    a.line(r - 50, y, r - 50, y + h)
    a.glyph(r - 25, y + h / 2, "", 14)
    r -= 50
    tw = a.mono(r - 18, y + h / 2, "20:14", 11, "text", "r")
    if not compact:
        dw = a.mono(r - 18 - tw - 18, y + h / 2, "TUE 01 DEC", 11, "muted", "r")
        r -= 18 + tw + 18 + dw + 18
    else:
        r -= 18 + tw + 18
    a.line(r, y, r, y + h)
    r = a.segmented(r - 18, y + 8, ["LIGHT", "DARK"], 1 if dark else 0) - 18
    a.line(r, y, r, y + h)
    vw = a.mono(r - 18, y + h / 2, "58", 11, "text", "r")
    mx = r - 18 - vw - 14 - 100
    for i in range(10):
        a.box(mx + i * 10, y + h / 2 - 3, 7, 6, "text" if i < 6 else "line", "text" if i < 6 else None)
    a.mono(mx - 12, y + h / 2, "VOL", 11, "muted", "r")


def launcher(a, x, y, w=640):
    rows = [
        ("APPLICATIONS", [("", "Papers", "Document viewer", "APP"), ("", "Pinta Paint", "Image editor", "APP")]),
        ("COMMANDS", [("", "Switch to Paper", "Light theme, everywhere", "COMMAND"), ("", "Choose wallpaper", "Open the wallpaper picker", "COMMAND")]),
        ("FILES", [("", "paper-lanterns.md", "~/Documents", "FILE")]),
    ]
    h = 62 + 4 + sum(34 + 46 * len(r) for _, r in rows) + 10 + 40
    a.box(x, y, w, h, fill="bg")
    a.glyph(x + 32, y + 31, "", 15, "muted")
    tw = a.text(x + 56, y + 31, "pa", 20)
    a.fill(x + 56 + tw + 2, y + 20, 1.5, 22, "text")
    a.line(x, y + 62, x + w, y + 62)
    cy = y + 66
    first = True
    for title, items in rows:
        a.mono(x + 22, cy + 20, title, 10)
        cy += 34
        for g, t, d, kind in items:
            if first:
                a.fill(x + 10, cy, w - 20, 46, "surface")
                a.fill(x + 10, cy, 2, 46, "text")
                first = False
            a.tile(x + 22, cy + 8, 30, g)
            tw = a.text(x + 66, cy + 23, t, 14)
            a.text(x + 66 + tw + 12, cy + 23, d, 13, "muted")
            a.mono(x + w - 24, cy + 23, kind, 9, align="r")
            cy += 46
    fy = y + h - 40
    a.line(x, fy, x + w, fy)
    a.mono(x + 22, fy + 20, "↑↓ MOVE   ↵ OPEN   ESC CLOSE", 9)
    a.mono(x + w - 22, fy + 20, "CTRL+K  ACTIONS", 9, align="r")
    return h


def cover(a, x, y, s):
    """Album art: folded paper under a low sun."""
    c = a.c
    c.save()
    c.rectangle(x, y, s, s)
    c.clip()
    a.fill(x, y, s, s, "#e9dccb")
    a.col("#d9845f")
    c.arc(x + s * 0.66, y + s * 0.36, s * 0.19, 0, math.tau)
    c.fill()
    for pts, col in [
        ([(0, 0.62), (0.34, 0.44), (0.62, 0.7), (0.3, 1), (0, 1)], "#8fa3b8"),
        ([(0.34, 0.44), (0.62, 0.7), (1, 0.5), (1, 0.8), (0.62, 1), (0.3, 1), (0.5, 0.62)], "#6f849c"),
        ([(0.62, 0.7), (1, 0.5), (1, 1), (0.3, 1)], "#53677f"),
        ([(0, 0.84), (0.4, 0.78), (0.7, 1), (0, 1)], "#b9c4cc"),
    ]:
        a.col(col)
        c.move_to(x + pts[0][0] * s, y + pts[0][1] * s)
        for px, py in pts[1:]:
            c.line_to(x + px * s, y + py * s)
        c.close_path()
        c.fill()
    c.restore()


def dashboard(a, x, y, dark=False, w=1120, h=546):
    a.box(x, y, w, h, fill="bg")
    L, R = x + 28, x + w - 28
    a.mono(L, y + 36, "TUESDAY 1 DECEMBER", 10)
    a.text(L, y + 70, "Good evening", 34, weight=300)
    a.text(R, y + 50, "20:14", 28, font=MONO, weight=300, align="r")
    a.mono(R, y + 80, "UP 2H 14M", 10, align="r")
    gy, gh = y + 108, h - 108 - 28
    a.box(L, gy, R - L, gh)
    npw = 452
    c1, c2 = L + npw, L + npw + (R - L - npw) / 2
    mid = gy + gh / 2
    a.line(c1, gy, c1, gy + gh)
    a.line(c2, gy, c2, gy + gh)
    a.line(c1, mid, R, mid)

    def head(hx, hy, hw, t, side, color):
        a.mono(hx + 18, hy + 19, t, 10, color)
        a.mono(hx + hw - 18, hy + 19, side, 9.5, align="r")
        a.line(hx, hy + 38, hx + hw, hy + 38)

    accent = "#9db4d0" if dark else "#53677f"
    a.fill(L + 1, gy + 1, npw - 1, 37, accent, 0.16)
    head(L, gy, npw, "NOW PLAYING", "SPOTIFY", accent)
    cover(a, L + 18, gy + 56, 240)
    a.box(L + 18, gy + 56, 240, 240)
    tx = L + 278
    a.text(tx, gy + 70, "Paper Lanterns", 18)
    a.text(tx, gy + 96, "Folding Cranes", 13)
    a.text(tx, gy + 118, "Hairlines", 13, "muted")
    by = gy + gh - 86
    a.fill(tx, by, npw - 296, 2, "line")
    a.fill(tx, by, (npw - 296) * 0.58, 2, accent)
    a.mono(tx, by + 16, "2:17", 9.5)
    a.mono(L + npw - 18, by + 16, "3:56", 9.5, align="r")
    for i, (g, bw) in enumerate([("", 34), ("", 60), ("", 34)]):
        bx = tx + [0, 42, 110][i]
        if i == 1:
            a.fill(bx, by + 34, bw, 34, accent)
            a.glyph(bx + bw / 2, by + 51, g, 12, "bg")
        else:
            a.box(bx, by + 34, bw, 34)
            a.glyph(bx + bw / 2, by + 51, g, 12)

    cw, ch = c2 - c1, gh / 2

    def card(cx, cy, title, side, color, icon, value, unit, foot, f):
        head(cx, cy, cw, title, side, color)
        a.tile(cx + 18, cy + 54, 42, icon, color + "_tint", color, 17)
        vw = a.text(cx + 76, cy + 75, value, 30, weight=300)
        a.text(cx + 76 + vw + 8, cy + 80, unit, 13, "muted")
        if f:
            a.spark(cx + 18, cy + 112, cw - 36, 40, color, f)
            a.line(cx + 18, cy + 152, cx + cw - 18, cy + 152)
        a.mono(cx + 18, cy + ch - 20, foot, 9.5)

    card(c1, gy, "CPU", "16 THREADS", "blue", "", "23", "%", "48°C · 3.9 GHZ · LOAD 1.42",
         lambda t: 0.25 + 0.18 * math.sin(t * 19) * math.sin(t * 5 + 1) + (0.5 if 0.55 < t < 0.6 else 0) + 0.12 * math.sin(t * 41))
    card(c2, gy, "GPU", "RTX", "green", "", "41", "%", "52°C · VRAM 3.1 / 8 GB · 96 W",
         lambda t: 0.15 + 0.5 / (1 + math.exp(-(t - 0.45) * 22)) + 0.08 * math.sin(t * 33))
    card(c1, mid, "MEMORY", "38% USED", "purple", "", "11.9", "/ 31.3 GB", "CACHE 12.4 GB · SWAP 0", None)
    for i in range(24):
        bx = c1 + 18 + i * (cw - 36) / 24
        a.box(bx, mid + 122, (cw - 36) / 24 - 3, 17, "purple" if i < 9 else "line", "purple" if i < 9 else None)
    card(c2, mid, "NETWORK", "ETHERNET", "ochre", "", "↓ 2.4 MB", "/s", "SINCE BOOT ↓ 8.2 GB · ↑ 0.9 GB",
         lambda t: max(0.04, 0.8 * math.exp(-((t - 0.3) * 9) ** 2) + 0.55 * math.exp(-((t - 0.75) * 12) ** 2) + 0.05 * math.sin(t * 50)))
    a.spark(c2 + 18, mid + 112, cw - 36, 40, "rust", lambda t: 0.08 + 0.16 * math.exp(-((t - 0.5) * 7) ** 2), 0.1)


def prompt(a, x, y, w=480):
    h = 272
    a.box(x, y, w, h, fill="bg")
    a.tile(x + 24, y + 22, 46, "", "ochre_tint", "ochre", 18)
    a.mono(x + 86, y + 33, "AUTHENTICATION REQUIRED", 10)
    a.text(x + 86, y + 58, "Mount the disk “Archive”", 15)
    a.line(x, y + 88, x + w, y + 88)
    a.mono(x + 24, y + 109, "ACTION", 10)
    a.text(x + 96, y + 109, "org.freedesktop.udisks2.filesystem-mount", 11.5, font=MONO)
    a.line(x, y + 130, x + w, y + 130)
    a.mono(x + 24, y + 154, "PASSWORD", 10)
    uw = a.mono(x + w - 24, y + 154, "you", 10, "text", "r")
    a.mono(x + w - 24 - uw - 8, y + 154, "AS", 10, align="r")
    a.box(x + 24, y + 168, w - 48, 38, "text")
    for i in range(7):
        a.c.arc(x + 42 + i * 12, y + 187, 3.2, 0, math.tau)
        a.col("text")
        a.c.fill()
    a.button(x + w - 24 - 130 - 8 - 84, y + 224, 84, 28, "CANCEL")
    a.button(x + w - 24 - 130, y + 224, 130, 28, "AUTHENTICATE", True)
    return h


def note(a, x, y, w, g, app, when, title, body, accent=None, meter=None, buttons=(), border=True, left=None):
    """A notification card. Returns its height."""
    h = 92 + (28 if meter is not None else 0) + (44 if buttons else 0)
    if border:
        a.box(x, y, w, h, "red" if accent else "line", "bg")
    a.tile(x + 18, y + 18, 42, g, accent and "rust_tint", accent or "text", 17)
    a.mono(x + 75, y + 25, app, 9, accent or "muted")
    a.mono(x + w - 44, y + 25, when, 9, align="r")
    a.glyph(x + w - 26, y + 25, "\uf00d", 10, "muted")
    a.text(x + 75, y + 47, title, 14, weight=500)
    a.text(x + 75, y + 68, body, 12.5, "muted")
    if meter is not None:
        n, mw = 20, w - 36 - 54
        for i in range(n):
            on = i < meter / 100 * n
            a.box(x + 18 + i * mw / n, y + 90, mw / n - 3, 8, "text" if on else "line", "text" if on else None)
        a.mono(x + w - 18, y + 94, f"{meter} %", 9, align="r")
    bw = (w - 36 - 8 * (len(buttons) - 1)) / max(1, len(buttons))
    for i, b in enumerate(buttons):
        a.box(x + 18 + i * (bw + 8), y + 88, bw, 32)
        a.text(x + 18 + i * (bw + 8) + bw / 2, y + 104, b, 12, align="c")
    if left is not None:
        a.fill(x + 1, y + h - 3, (w - 2) * left, 2, "text")
    return h


def notifications(a, dark):
    w, h = 1280, 600
    wallpaper(a, 0, 0, w, h, dark)
    bar(a, 0, 0, w, dark=dark)
    a.box(0, 38, 420, h - 38, fill="bg")
    a.text(20, 78, "Notifications", 22)
    a.mono(20, 102, "6 NOTIFICATIONS", 9.5)
    a.button(302, 70, 98, 28, "CLEAR ALL")
    a.text(20, 136, "Do not disturb", 13)
    a.segmented(400, 125, ["ON", "OFF"], 1)
    a.line(0, 166, 420, 166)
    y = 186
    for g, app, when, title, body, more in (
        ("\uf0e0", "MAIL", "NOW", "Mia", "Are you coming tonight?", 2),
        ("\uf121", "BUILD", "4M", "All tests passed", "main, 129 tests in 3 seconds", 1),
    ):
        hh = 92
        a.box(20, y, 380, hh + 36, fill="bg")
        note(a, 20, y, 380, g, app, when, title, body, border=False)
        a.line(20, y + hh, 400, y + hh)
        a.mono(38, y + hh + 18, f"{more} MORE", 9.5)
        a.mono(382, y + hh + 18, f"CLEAR {more + 1}", 9.5, align="r")
        y += hh + 36 + 18
    note(a, 20, y, 380, "\uf019", "DOWNLOADS", "1H", "Download finished", "linux-7.3.tar.xz")
    x, y = w - 380 - 14, 52
    y += note(a, x, y, 380, "\uf071", "POWER", "NOW", "Battery is almost empty", "Plug it in, or it turns off in two minutes.", "red") + 10
    y += note(a, x, y, 380, "\uf019", "DOWNLOADS", "NOW", "Downloading", "holiday.zip", meter=65, left=0.8) + 10
    note(a, x, y, 380, "\uf1e0", "SHARE", "NOW", "Mia wants to share a file", "holiday.zip, 14 MB", buttons=("Accept", "Decline"), left=0.6)


def terminal(a, x, y, w, h):
    a.box(x, y, w, h, "text", "bg")
    L, t = x + 20, y + 28
    k = a.text(L, t, "=^･ω･^=", 12, "muted", MONO)
    a.fill(L + k + 14, t - 10, 26, 20, "solid_bg")
    a.text(L + k + 27, t, "火", 13, "solid_fg", CJK, 500, align="c")
    a.mono(L + k + 54, t, "TUE 01 DEC · 20:14 · UP 2H 14M", 11, track=0.6)

    def ps(yy, path, branch, cmd):
        a.fill(L, yy - 10, 24, 20, "solid_bg")
        a.text(L + 12, yy, "場", 12, "solid_fg", CJK, align="c")
        pw = a.text(L + 34, yy, path, 12, "text", MONO)
        bx = L + 34 + pw + 14
        a.box(bx, yy - 10, 24, 20, "green")
        a.text(bx + 12, yy, "枝", 12, "green", CJK, align="c")
        a.text(bx + 32, yy, branch, 12, "green", MONO)
        a.fill(L, yy + 18, 8, 8, "green")
        a.text(L + 18, yy + 22, cmd, 12, "text", MONO)

    ps(t + 44, "~/papershell", "main", "cargo test")
    for i, (s, col) in enumerate([("running 36 tests", "muted"), ("test bspwm::tests::focus_repeats_are_not_changes ... ok", "text"),
                                  ("test bspwm::tests::sends_remapped_window_home ... ok", "text"), ("test result: ok. 36 passed", "green")]):
        a.text(L, t + 96 + i * 21, s, 12, col, MONO)
    ps(t + 200, "~/papershell", "main", "papershell theme toggle")


def settings_small(a, x, y, w, h):
    a.box(x, y, w, h, fill="bg")
    sw = 150
    a.line(x + sw, y, x + sw, y + h)
    a.mono(x + 18, y + 24, "PAPERSHELL", 8.5)
    a.text(x + 18, y + 46, "Settings", 17)
    for i, (g, s) in enumerate([("", "Appearance"), ("", "Workspaces"), ("", "Launcher"), ("", "Audio"), ("", "Power")]):
        ry = y + 72 + i * 32
        if i == 1:
            a.fill(x + 1, ry, sw - 1, 32, "surface")
            a.fill(x + 1, ry, 2, 32, "text")
        a.glyph(x + 26, ry + 16, g, 11, "text" if i == 1 else "muted")
        a.text(x + 42, ry + 16, s, 12, "text" if i == 1 else "muted")
    L, R = x + sw + 24, x + w - 24
    a.text(L, y + 36, "Workspaces", 20)
    a.mono(L, y + 72, "LAYOUT", 8.5)
    a.box(L, y + 86, R - L, 132)
    for i, (t, d) in enumerate([("Per monitor", "Super+1 to 9 reach them."), ("Numbering", "Counts on from one to the next.")]):
        ry = y + 86 + i * 66
        if i:
            a.line(L, ry, R, ry)
        a.text(L + 14, ry + 25, t, 13)
        a.text(L + 14, ry + 44, d, 11, "muted")
    a.box(R - 110, y + 106, 96, 26)
    a.text(R - 96, y + 119, "−", 12, align="c")
    a.mono(R - 62, y + 119, "3", 11, "text", "c")
    a.text(R - 28, y + 119, "+", 12, align="c")
    a.line(R - 80, y + 106, R - 80, y + 132)
    a.line(R - 44, y + 106, R - 44, y + 132)
    a.segmented(R - 14, y + 172, ["CONTINUE", "RESTART"], 0, 26, 8, 8)


def wallpaper(a, x, y, w, h, dark, sun_up=True):
    """Hills of folded paper."""
    c = a.c
    c.save()
    c.rectangle(x, y, w, h)
    c.clip()
    if dark:
        sky, sun, hills = "#1a1b1f", "#cfc6b4", ["#23252b", "#1f2127", "#191b20", "#141519"]
    else:
        sky, sun, hills = "#e6e1d6", "#d98f6d", ["#d3d0c6", "#c1c2bb", "#a9aeac", "#8d9699"]
    a.fill(x, y, w, h, sky)
    if sun_up:
        a.col(sun)
        c.arc(x + w * 0.5, y + h * 0.3, 92, 0, math.tau)
        c.fill()
    for i, col in enumerate(hills):
        base = y + h * (0.52 + i * 0.13)
        c.move_to(x, y + h)
        n = 7 + i
        for k in range(n + 1):
            px = x + w * k / n
            py = base - (70 - i * 8) * abs(math.sin(k * 2.1 + i * 1.7))
            c.line_to(px, py)
        c.line_to(x + w, y + h)
        c.close_path()
        a.col(col)
        c.fill()
    c.restore()


# ───────────────────────────── Pictures ─────────────────────────────


def save(name, w, h, draw, themes=("light", "dark")):
    for t in themes:
        path = HERE / (f"{name}-{t}.svg" if len(themes) > 1 else f"{name}.svg")
        s = cairo.SVGSurface(str(path), w, h)
        s.set_document_unit(cairo.SVGUnit.PX)
        a = Art(cairo.Context(s), THEMES[t])
        draw(a, t == "dark")
        s.finish()
        # Whole-number-ish coordinates keep the files small.
        svg = re.sub(r"(\d+\.\d{2})\d+", r"\1", path.read_text())
        path.write_text(svg)
        print(f"{path.name:28} {path.stat().st_size // 1024:5} KB")


def desktop(a, dark, w, h):
    wallpaper(a, 0, 0, w, h, dark, False)
    bar(a, 0, 0, w, dark=dark)
    m, g = 24, 14
    top = 38 + m
    cw = (w - 2 * m - g) / 2
    terminal(a, m, top, cw, 330)
    settings_small(a, m + cw + g, top, cw, 330)
    # A strip of the dashboard's grid below
    y, hh = top + 330 + g, h - (top + 330 + g) - m
    cards = [("CPU", "blue", "", "23", "%"), ("GPU", "green", "", "41", "%"), ("MEMORY", "purple", "", "11.9", "GB"),
             ("NETWORK", "ochre", "", "2.4", "MB/s")]
    iw = (w - 2 * m) / 4
    a.box(m, y, w - 2 * m, hh, fill="bg")
    for i, (t, col, ic, v, u) in enumerate(cards):
        cx = m + i * iw
        if i:
            a.line(cx, y, cx, y + hh)
        a.mono(cx + 18, y + 22, t, 10, col)
        a.tile(cx + 18, y + 42, 42, ic, col + "_tint", col, 17)
        vw = a.text(cx + 74, y + 63, v, 28, weight=300)
        a.text(cx + 74 + vw + 7, y + 68, u, 12, "muted")
        a.spark(cx + 18, y + 100, iw - 36, hh - 120, col, lambda t, i=i: 0.3 + 0.22 * math.sin(t * (11 + i * 4) + i) + 0.14 * math.sin(t * 37 + i * 2))


def hero(a, dark):
    """The same desktop, half Paper, half Ink."""
    w, h, x0, y0 = 1280, 820, 40, 196
    dw, dh = w - 80, 584
    c = a.c
    a.fill(0, 0, w, h, "bg")
    a.mono(x0, 44, "A DESKTOP SHELL FOR BSPWM", 12)
    a.text(x0 - 4, 106, "papershell", 78, weight=200, track=-2.5)
    a.mono(w - x0, 44, "RUST · GTK 4 · X11", 12, align="r")
    a.text(w - x0, 98, "紙", 72, "text", CJK, 200, align="r")
    a.text(w - x0 - 100, 88, "One quiet, paper-like desktop.", 17, "text", align="r")
    a.text(w - x0 - 100, 116, "Light and dark, everywhere at once.", 17, "muted", align="r")
    a.line(x0, 164, w - x0, 164)
    for ink, (cx, cw) in ((False, (0, dw / 2)), (True, (dw / 2, dw / 2))):
        c.save()
        c.rectangle(x0 + cx, y0, cw, dh)
        c.clip()
        c.translate(x0, y0)
        desktop(Art(c, THEMES["dark" if ink else "light"]), ink, dw, dh)
        c.restore()
    a.box(x0, y0, dw, dh, "text")
    # The handle of the toggle, on the fold
    mx, my = x0 + dw / 2, y0 + dh
    a.fill(mx - 0.75, y0, 1.5, dh, "#8a8780")
    c.save()
    c.translate(mx - 66, my - 16)
    a.fill(0, 0, 66, 32, "#f3f2ee")
    a.fill(66, 0, 66, 32, "#121212")
    a.col("#8a8780")
    c.set_line_width(1)
    c.rectangle(0.5, 0.5, 131, 31)
    c.stroke()
    a.mono(33, 16, "LIGHT", 10, "#111111", "c")
    a.mono(99, 16, "DARK", 10, "#f3f2ee", "c")
    c.restore()


def frame(draw, w, h):
    def f(a, dark):
        a.fill(0, 0, w, h, "surface")
        draw(a, dark)
    return f


def palette_art(a, dark):
    w, h = 1280, 200
    a.fill(0, 0, w, h, "bg")
    a.box(0, 0, w, h)
    main = [("bg", "PAGE"), ("surface", "SURFACE"), ("line", "HAIRLINE"), ("muted", "LABEL"), ("text", "INK")]
    acc = ["blue", "green", "purple", "ochre", "rust", "pink", "red"]
    n = len(main) + len(acc)
    cw = w / n
    for i, (k, label) in enumerate(main + [(k, k.upper()) for k in acc]):
        x = i * cw
        if i:
            a.line(x, 0, x, h)
        a.fill(x + 18, 24, cw - 36, 84, k)
        a.box(x + 18, 24, cw - 36, 84)
        a.mono(x + 18, 138, label, 9.5, "text", track=1.2)
        a.mono(x + 18, 162, a.p[k], 9.5, track=0.3)


def anatomy(a, dark):
    w, h = 1280, 190
    a.fill(0, 0, w, h, "surface")
    a.box(40, 34, w - 80, 38, fill="bg")
    bar(a, 41, 34, w - 82, dark=dark)
    notes = [(41 + 23, "BELL", "Notifications"), (41 + 46 + 68, "一 二 三", "One set per monitor, any labels"), (770, "VOLUME", "Scroll to change, click for devices"),
             (966, "LIGHT | DARK", "Switches the whole desktop"), (1214, "SESSION", "Lock to shut down")]
    for x, t, d in notes:
        a.line(x, 78, x, 104, "muted")
        al = "r" if x > 1100 else "l" if x < 300 else "c"
        tx = x + (26 if al == "r" else 0 if t == "BELL" else 0)
        if "一" in t:
            a.text(tx, 122, t, 12, "text", CJK, align=al)
        else:
            a.mono(tx, 122, t, 10, "text", al)
        a.text(tx, 146, d, 11.5, "muted", align=al)


def architecture(a, dark):
    w, h = 1280, 470
    a.fill(0, 0, w, h, "bg")
    a.box(0, 0, w, h)

    def node(x, y, nw, nh, kicker, title, lines, color=None, solid=False):
        a.box(x, y, nw, nh, "text" if solid else "line", "bg")
        if color:
            a.fill(x + 1, y + 1, nw - 2, 5, color)
        a.mono(x + 20, y + 30, kicker, 9.5, color or "muted")
        a.text(x + 20, y + 56, title, 18)
        for i, s in enumerate(lines):
            a.text(x + 20, y + 86 + i * 21, s, 12.5, "muted")

    def arrow(x1, y1, x2, y2, label=None, lx=0, ly=0):
        a.line(x1, y1, x2, y2, "muted")
        ang = math.atan2(y2 - y1, x2 - x1)
        a.col("muted")
        o = 0.5
        a.c.move_to(x2 + (o if x1 == x2 else 0), y2 + (o if y1 == y2 else 0))
        for s in (2.65, -2.65):
            a.c.line_to(x2 + (o if x1 == x2 else 0) + 9 * math.cos(ang + s), y2 + (o if y1 == y2 else 0) + 9 * math.sin(ang + s))
        a.c.close_path()
        a.c.fill()
        if label:
            a.mono((x1 + x2) / 2 + lx, (y1 + y2) / 2 + ly, label, 9.5, "text", "c", 1.2)

    node(40, 40, 350, 160, "SETTINGS", "papershell-settings", ["A normal window, on its own", "Uses nothing while closed"], "purple")
    node(890, 40, 350, 200, "SHELL", "papershell", ["Bar, panels, launcher, dashboard,", "wallpaper picker, password prompt", "One process, reloads in place"], "blue", True)
    node(465, 40, 350, 92, "FILE", "config.toml", [], "ochre")
    arrow(390, 86, 464, 86, "WRITES", 0, -16)
    arrow(815, 86, 889, 86, "APPLIES", 0, -16)
    arrow(390, 168, 889, 168, "THEME, WALLPAPER, RESTART · D-BUS", 0, -16)
    node(40, 300, 775, 130, "CORE", "papershell-core", ["Config, palette, saved state and wallpaper index, shared by both programs"], "green")
    arrow(215, 300, 215, 201)
    a.line(815, 365, 1065, 365, "muted")
    arrow(1065, 365, 1065, 241)
    a.mono(940, 350, "SHARED CODE", 9.5, "text", "c", 1.2)
    a.mono(890, 408, "TALKS TO  BSPWM · POLKIT · MPRIS · PULSE", 9.5, track=1.2)


def social(a, dark):
    w, h = 1280, 640
    a.fill(0, 0, w, h, "bg")
    a.fill(w / 2, 0, w / 2, h, "#121212")
    a.mono(64, 72, "A DESKTOP SHELL FOR BSPWM", 14)
    a.c.save()
    for clip, p in (((0, w / 2), THEMES["light"]), ((w / 2, w / 2), THEMES["dark"])):
        a.c.save()
        a.c.rectangle(clip[0], 0, clip[1], h)
        a.c.clip()
        b = Art(a.c, p)
        b.text(w / 2, h / 2, "papershell", 168, "text", SANS, 200, -6, "c")
        a.c.restore()
    a.c.restore()
    a.text(64, h - 72, "紙", 44, "text", CJK, 300)
    Art(a.c, THEMES["dark"]).mono(w - 64, h - 72, "RUST · GTK 4 · X11", 14, align="r")


if __name__ == "__main__":
    save("hero", 1280, 820, hero)
    save("bar", 1280, 190, anatomy)
    save("launcher", 720, 640, frame(lambda a, d: launcher(a, 40, 98), 720, 640))
    save("dashboard", 1280, 626, frame(lambda a, d: dashboard(a, 80, 40, d), 1280, 626))
    save("notifications", 1280, 600, notifications)
    save("prompt", 720, 640, frame(lambda a, d: (wallpaper(a, 0, 0, 720, 640, d), prompt(a, 120, 176)), 720, 640))
    save("palette", 1280, 200, palette_art)
    save("architecture", 1280, 470, architecture)
    save("social", 1280, 640, social, ("light",))
