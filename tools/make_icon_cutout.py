# Cuts the StoryFilm icon out of its black background (run once; output is committed).
# Usage: python3 tools/make_icon_cutout.py assets/icon/storyfilm-source.png assets/icon
import sys
from PIL import Image, ImageDraw, ImageFilter
src, outdir = sys.argv[1], sys.argv[2]
im = Image.open(src).convert('RGB')
w, h = im.size
px = im.load()
# Flood fill near-black pixels connected to the image border: that is the
# background outside the rounded square. It becomes transparent.
mask = Image.new('L', (w, h), 255)
m = mask.load()
seen = bytearray(w * h)
stack = [(x, 0) for x in range(w)] + [(x, h - 1) for x in range(w)] + [(0, y) for y in range(h)] + [(w - 1, y) for y in range(h)]
while stack:
    x, y = stack.pop()
    i = y * w + x
    if seen[i]:
        continue
    seen[i] = 1
    if max(px[x, y]) > 40:
        continue
    m[x, y] = 0
    for nx, ny in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
        if 0 <= nx < w and 0 <= ny < h and not seen[ny * w + nx]:
            stack.append((nx, ny))
mask = mask.filter(ImageFilter.GaussianBlur(1.2))
rgba = im.copy()
rgba.putalpha(mask)
# Trim to the visible square.
bbox = mask.point(lambda a: 255 if a > 8 else 0).getbbox()
rgba = rgba.crop(bbox)
side = max(rgba.size)
sq = Image.new('RGBA', (side, side), (0, 0, 0, 0))
sq.paste(rgba, ((side - rgba.size[0]) // 2, (side - rgba.size[1]) // 2))
sq.save(f'{outdir}/storyfilm-icon.png')
print('bbox', bbox, 'side', side)
