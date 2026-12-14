# Makes the Android launcher icons from assets/icon/storyfilm-icon.png.
# Usage: python3 tools/make_android_icons.py assets/icon/storyfilm-icon.png android/app/src/main/res [preview.png]
import sys
from PIL import Image, ImageDraw

src, res = sys.argv[1], sys.argv[2]
icon = Image.open(src).convert('RGBA')
BACKGROUND = (11, 22, 80, 255)  # deep blue behind the art in adaptive icons
DENSITIES = {'mdpi': 1, 'hdpi': 1.5, 'xhdpi': 2, 'xxhdpi': 3, 'xxxhdpi': 4}
# The art fills 68 of the 108 dp adaptive layer, so launchers that cut a
# circle keep the whole "StoryFilm" word.
ART_DP = 68

def save(img, path):
    import os
    os.makedirs(os.path.dirname(path), exist_ok=True)
    img.save(path, optimize=True)

for name, scale in DENSITIES.items():
    legacy = round(48 * scale)
    save(icon.resize((legacy, legacy), Image.LANCZOS), f'{res}/mipmap-{name}/ic_launcher.png')
    save(icon.resize((legacy, legacy), Image.LANCZOS), f'{res}/mipmap-{name}/ic_launcher_round.png')
    layer = round(108 * scale)
    art = round(ART_DP * scale)
    fg = Image.new('RGBA', (layer, layer), (0, 0, 0, 0))
    fg.paste(icon.resize((art, art), Image.LANCZOS), ((layer - art) // 2, (layer - art) // 2))
    save(fg, f'{res}/mipmap-{name}/ic_launcher_foreground.png')

if len(sys.argv) > 3:
    # Preview: circle, squircle-ish and rounded square, as launchers show it.
    size = 432
    art = round(size * ART_DP / 108)
    layer = Image.new('RGBA', (size, size), BACKGROUND)
    layer.alpha_composite(icon.resize((art, art), Image.LANCZOS), ((size - art) // 2, (size - art) // 2))
    visible = round(size * 72 / 108)
    off = (size - visible) // 2
    view = layer.crop((off, off, off + visible, off + visible))
    shapes = []
    for kind in ('circle', 'squircle', 'rounded'):
        m = Image.new('L', (visible, visible), 0)
        d = ImageDraw.Draw(m)
        if kind == 'circle':
            d.ellipse((0, 0, visible - 1, visible - 1), fill=255)
        elif kind == 'squircle':
            d.rounded_rectangle((0, 0, visible - 1, visible - 1), radius=visible * 0.38, fill=255)
        else:
            d.rounded_rectangle((0, 0, visible - 1, visible - 1), radius=visible * 0.18, fill=255)
        tile = Image.new('RGBA', (visible, visible), (0, 0, 0, 0))
        tile.paste(view, (0, 0), m)
        shapes.append(tile)
    sheet = Image.new('RGBA', (visible * 3 + 80, visible + 40), (240, 240, 245, 255))
    for i, t in enumerate(shapes):
        sheet.alpha_composite(t, (20 + i * (visible + 20), 20))
    sheet.save(sys.argv[3])
