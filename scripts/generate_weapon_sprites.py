#!/usr/bin/env python3
"""Generate anti-tank and mortar weapon overlay sprite sheets from `weapon_rifle.png`.

Weapon sheets overlay `soldiers.png` (same 512x768 size, 64x64 cells). In each cell, the rifle is
a vertical line pointing north: its top pixel is the muzzle, its height follows the animation
frame. Anti-tank weapons are drawn anchored on this muzzle, with the same length, so they follow
soldier gestures exactly like the rifle and machine gun sheets.

Usage: python3 scripts/generate_weapon_sprites.py [MOD_DIR ...] (default: mods/std1 mods/tests1)
"""

import sys
from pathlib import Path

from PIL import Image

CELL = 64

# Palette (kept close to the rifle/machine gun ones)
TRANSPARENT = (0, 0, 0, 0)
BLACK = (35, 36, 30, 255)
STEEL_DARK = (50, 52, 58, 255)
STEEL = (95, 98, 106, 255)
WOOD = (85, 54, 28, 255)
OLIVE_DARK = (58, 63, 36, 255)
OLIVE = (78, 85, 48, 255)
OLIVE_LIGHT = (104, 112, 64, 255)
KHAKI_DARK = (70, 72, 52, 255)
KHAKI = (98, 100, 72, 255)
SAND = (128, 122, 82, 255)
SAND_LIGHT = (150, 144, 100, 255)


def rocket_launcher(px, x, y, length):
    """Long 2 pixels tube (bazooka, panzerschreck), sticking out behind the shoulder"""
    top, bottom = y - 2, y + length + 1
    for yy in range(top, bottom + 1):
        px(x, yy, OLIVE)
        px(x + 1, yy, OLIVE_LIGHT)
    # Muzzle and rear openings
    px(x, top, OLIVE_DARK)
    px(x + 1, top, OLIVE_DARK)
    px(x, bottom, BLACK)
    px(x + 1, bottom, BLACK)
    # Front sight and pistol grip
    px(x - 1, top + 3, STEEL_DARK)
    grip = y + length // 2
    px(x + 2, grip, WOOD)
    px(x + 2, grip + 1, WOOD)


def spigot_mortar(px, x, y, length):
    """Wide and short body (PIAT): bomb in its front trough, shoulder pad at its rear"""
    # Bomb nose in the trough
    px(x, y, KHAKI_DARK)
    px(x, y + 1, KHAKI)
    px(x, y + 2, KHAKI)
    # Trough sides
    for yy in range(y + 1, y + 4):
        px(x - 1, yy, STEEL_DARK)
        px(x + 1, yy, STEEL_DARK)
    # Body
    for yy in range(y + 4, y + length):
        px(x - 1, yy, KHAKI_DARK)
        px(x, yy, KHAKI)
        px(x + 1, yy, KHAKI_DARK)
    # Trigger guard and shoulder pad
    trigger = y + 4 + (length - 4) // 2
    px(x + 2, trigger, STEEL)
    for xx in (x - 1, x, x + 1):
        px(xx, y + length, BLACK)


def recoilless_launcher(px, x, y, length):
    """Thin tube with a big warhead at its front (panzerfaust)"""
    # Warhead (wider than the tube)
    px(x, y - 1, OLIVE_DARK)
    for yy in range(y, y + 3):
        px(x - 1, yy, OLIVE_DARK)
        px(x, yy, OLIVE)
        px(x + 1, yy, OLIVE_LIGHT)
    px(x, y + 3, OLIVE_DARK)
    # Tube
    for yy in range(y + 4, y + length):
        px(x, yy, SAND)
        px(x + 1, yy, SAND_LIGHT)
    # Flip-up sight
    px(x + 2, y + 5, BLACK)


def mortar(px, x, y, length):
    """Short and thick tube (infantry mortar) on a square baseplate, with a bipod at its front"""
    # Muzzle
    px(x, y, BLACK)
    px(x + 1, y, BLACK)
    # Tube
    for yy in range(y + 1, y + length):
        px(x, yy, STEEL_DARK)
        px(x + 1, yy, STEEL)
    # Bipod legs, spread from the upper third of the tube
    joint = y + length // 3
    for d in range(1, 4):
        px(x - d, joint + d, OLIVE_DARK)
        px(x + 1 + d, joint + d, OLIVE_DARK)
    # Baseplate
    for xx in range(x - 2, x + 4):
        px(xx, y + length, OLIVE)
        px(xx, y + length + 1, OLIVE_DARK)


WEAPONS = {
    "weapon_rocket_launcher.png": rocket_launcher,
    "weapon_spigot_mortar.png": spigot_mortar,
    "weapon_recoilless_launcher.png": recoilless_launcher,
    "weapon_mortar.png": mortar,
}


def generate(sprites: Path):
    rifle = Image.open(sprites / "weapon_rifle.png").convert("RGBA")
    columns, rows = rifle.width // CELL, rifle.height // CELL

    for name, draw in WEAPONS.items():
        sheet = Image.new("RGBA", rifle.size, TRANSPARENT)

        for row in range(rows):
            for column in range(columns):
                left, top = column * CELL, row * CELL
                bbox = rifle.crop((left, top, left + CELL, top + CELL)).getbbox()
                if bbox is None:
                    continue  # No weapon in this frame (dead, etc.)

                def px(x, y, color, left=left, top=top):
                    if 0 <= x < CELL and 0 <= y < CELL:
                        sheet.putpixel((left + x, top + y), color)

                # Muzzle is the rifle top pixel, rifle height is the weapon length
                x, y, _, bottom = bbox
                draw(px, x, y, bottom - y)

        sheet.save(sprites / name)
        print(f"Generated {sprites / name}")


def main():
    mods = sys.argv[1:] or ["mods/std1", "mods/tests1"]
    for mod_ in mods:
        generate(Path(mod_) / "sprites")


if __name__ == "__main__":
    main()
