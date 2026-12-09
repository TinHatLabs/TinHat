#!/usr/bin/env python3
# tray-icons.py — UI audit ws05: the tray icon's four states from the app icon (crates/app/assets/appicon/tinhat-256.png).
# Re-runnable, deterministic (Pillow): python3 -I tools/tray/tray-icons.py [REPO_ROOT]
#   tinhat-tray.png         the hat, cropped to its outline and centred so it fills the tray's small square
#   tinhat-tray-unread.png  + a red dot top right (something waits for you; the same red as the Windows taskbar badge)
#   tinhat-tray-call.png    + a green dot bottom right (you're in a call)
#   tinhat-tray-muted.png   + an amber dot bottom right (you're in a call, muted)
# Each dot sits in a transparent cut-out ring so it reads on light and dark panels. Drawn at 256 px, written at 64 px
# (Qt scales down to the panel's 16–32 px).
import os, sys
from PIL import Image, ImageDraw

root = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..")
src = os.path.join(root, "crates/app/assets/appicon/tinhat-256.png")
out = os.path.join(root, "crates/app/assets/appicon")
S, OUT = 256, 64
RED, GREEN, AMBER = (229, 72, 77, 255), (48, 164, 108, 255), (245, 165, 36, 255)

hat = Image.open(src).convert("RGBA")
hat = hat.crop(hat.getbbox())
k = (S - 8) / max(hat.size)                     # 4 px margin at 256 = 1 px at 64
hat = hat.resize((round(hat.width * k), round(hat.height * k)), Image.LANCZOS)
base = Image.new("RGBA", (S, S), (0, 0, 0, 0))
base.alpha_composite(hat, ((S - hat.width) // 2, (S - hat.height) // 2))

def with_dot(color, corner):
    im = base.copy()
    r, gap = 50, 14                             # dot radius / cut-out ring at 256 px (≈ 6 px dot at 32 px)
    cx = S - r - 4
    cy = r + 4 if corner == "top" else S - r - 4
    mask = Image.new("L", (S, S), 255)
    ImageDraw.Draw(mask).ellipse((cx - r - gap, cy - r - gap, cx + r + gap, cy + r + gap), fill=0)
    a = im.getchannel("A")
    im.putalpha(Image.composite(a, Image.new("L", (S, S), 0), mask))
    ImageDraw.Draw(im).ellipse((cx - r, cy - r, cx + r, cy + r), fill=color)
    return im

for name, im in (("tinhat-tray.png", base), ("tinhat-tray-unread.png", with_dot(RED, "top")),
                 ("tinhat-tray-call.png", with_dot(GREEN, "bottom")), ("tinhat-tray-muted.png", with_dot(AMBER, "bottom"))):
    im.resize((OUT, OUT), Image.LANCZOS).save(os.path.join(out, name), optimize=True)
    print("wrote", name)
