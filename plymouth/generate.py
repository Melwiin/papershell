#!/usr/bin/env python3
"""Draws the boot splash in both themes: themes/papershell-ink, themes/papershell-paper.

Colors come from crates/core/src/theme.rs, sizes from papershell.script. Needs
rsvg-convert, JetBrains Mono and Noto Sans CJK.
"""

import re
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = (HERE / "papershell.script").read_text()
RUST = (HERE.parent / "crates/core/src/theme.rs").read_text()

KANJI = {"boot": "起", "shutdown": "休", "reboot": "再", "update": "新", "welcome": "迎"}
LABEL = {
    "boot": "STARTING", "shutdown": "SHUTTING DOWN", "reboot": "RESTARTING", "update": "UPDATING", "password": "PASSWORD",
    # Only for the login screen, which goes on where the splash ends.
    "login": "LOGIN", "check": "CHECKING", "welcome": "WELCOME",
}
BUTTONS = {"restart": "RESTART", "poweroff": "SHUT DOWN"}


def size(name):
    return int(re.search(rf"^{name} = (\d+);", SCRIPT, re.M)[1])


WIDTH, HEAD, BODY, FOOT, PAD = (size(n) for n in ("WIDTH", "HEAD", "BODY", "FOOT", "PAD"))
HEIGHT = HEAD + BODY + FOOT


def palette(name):
    block = re.search(rf"pub static {name}: Palette = Palette \{{(.*?)\n\}};", RUST, re.S)[1]
    return dict(re.findall(r'^    (\w+): "(#[0-9a-f]{6})"', block, re.M))


def png(path, w, h, body):
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">{body}</svg>'
    subprocess.run(["rsvg-convert", "-o", path], input=svg.encode(), check=True)


def mono(text, color, anchor="start", x=0, y=12):
    family = "JetBrains Mono, JetBrainsMono Nerd Font, monospace"
    return (
        f'<text x="{x}" y="{y}" font-family="{family}" font-size="11" letter-spacing="2.6" '
        f'text-anchor="{anchor}" fill="{color}">{text}</text>'
    )


def kanji(text, color, px):
    side = round(px * 1.3)
    return side, (
        f'<text x="{side / 2}" y="{side * 0.5 + px * 0.375}" font-family="Noto Sans CJK JP" font-weight="300" '
        f'font-size="{px}" text-anchor="middle" fill="{color}">{text}</text>'
    )


def theme(slug, title, p):
    out = HERE / "themes" / f"papershell-{slug}"
    out.mkdir(parents=True, exist_ok=True)
    line, text, muted = p["line"], p["text"], p["muted"]

    # Hairlines on whole pixels.
    png(out / "card.png", WIDTH, HEIGHT, (
        f'<rect x=".5" y=".5" width="{WIDTH - 1}" height="{HEIGHT - 1}" fill="{p["bg"]}" stroke="{line}"/>'
        f'<path d="M0 {HEAD - .5}H{WIDTH}M0 {HEAD + BODY + .5}H{WIDTH}" stroke="{line}"/>'
        + mono("PAPERSHELL", muted, x=PAD, y=26)
    ))
    for name, sign in KANJI.items():
        side, body = kanji(sign, text, 112)
        png(out / f"kanji-{name}.png", side, side, body)
    side, body = kanji("鍵", text, 64)
    png(out / "kanji-key.png", side, side, body)
    for name, label in LABEL.items():
        # 11 px of JetBrains Mono are 6.6 wide, plus the tracking.
        w = round(len(label) * 9.2 - 0.6)
        png(out / f"label-{name}.png", w, 16, mono(label, text))
    for name, label in BUTTONS.items():
        png(out / f"button-{name}.png", round(len(label) * 9.2 - 0.6), 16, mono(label, muted))
    png(out / "entry-wrong.png", 320, 40, f'<rect x=".5" y=".5" width="319" height="39" fill="{p["bg"]}" stroke="{p["red"]}"/>')
    png(out / "cell.png", 11, 7, f'<rect x=".5" y=".5" width="10" height="6" fill="none" stroke="{line}"/>')
    png(out / "cell-on.png", 11, 7, f'<rect width="11" height="7" fill="{text}"/>')
    png(out / "entry.png", 320, 40, f'<rect x=".5" y=".5" width="319" height="39" fill="{p["bg"]}" stroke="{text}"/>')
    png(out / "bullet.png", 7, 7, f'<rect width="7" height="7" fill="{text}"/>')

    def rgb(prefix, color):
        # A little more: Plymouth cuts off instead of rounding.
        v = [min((int(color[i:i + 2], 16) + 0.3) / 255, 1) for i in (1, 3, 5)]
        return "".join(f"{prefix}_{c} = {x:.4f};\n" for c, x in zip("RGB", v))

    name = f"papershell-{slug}"
    (out / f"{name}.script").write_text(rgb("BG", p["bg"]) + rgb("MUTED", muted) + "\n" + SCRIPT)
    (out / f"{name}.plymouth").write_text(
        "[Plymouth Theme]\n"
        f"Name=papershell {title}\n"
        "Description=One card, like the rest of papershell\n"
        "ModuleName=script\n\n"
        "[script]\n"
        f"ImageDir=/usr/share/plymouth/themes/{name}\n"
        f"ScriptFile=/usr/share/plymouth/themes/{name}/{name}.script\n"
    )


if __name__ == "__main__":
    theme("ink", "Ink", palette("INK"))
    theme("paper", "Paper", palette("PAPER"))
