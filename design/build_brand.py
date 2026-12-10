#!/usr/bin/env python3
"""Builds the MassiveEQ lockups and web fonts from the OFL source fonts.

Usage: build_brand.py DotGothic16-Regular.ttf Inter.ttf JetBrainsMono.ttf
Needs fonttools and brotli. Writes design/brand/*.svg, site/logo.svg and site/fonts/{inter,mono}.woff2.
The M is DotGothic16's own capital M, the same shape as monogram.svg.
"""
import re
import sys
from pathlib import Path
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools import subset
from build_android_brand import build_android_brand

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "design" / "brand"
INK, PAPER = "#0B0B0C", "#F2F2EE"
CAP = 787  # DotGothic16 cap height; glyphs sit on y = CAP after flipping.

dot = TTFont(sys.argv[1])
glyphs, cmap = dot.getGlyphSet(), dot.getBestCmap()


def path(text, x=0.0, y=0.0, scale=1.0, tracking=0):
    pen = SVGPathPen(glyphs)
    for ch in text:
        name = cmap[ord(ch)]
        glyphs[name].draw(TransformPen(pen, (scale, 0, 0, -scale, x, y + CAP * scale)))
        x += (glyphs[name].width + tracking) * scale
    return pen.getCommands(), x


def svg(name, w, h, body, title):
    (OUT / name).write_text(
        # crispEdges keeps the pixel lettering's square edges sharp at any size.
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:g} {h:g}" role="img" shape-rendering="crispEdges">'
        f"<title>{title}</title>{body}</svg>\n"
    )


def lockups(color, suffix):
    # M_EQ: glyphs trimmed of side bearings so the lockup is tight.
    d, x = path("M_EQ", x=-28, tracking=-40)
    svg(f"lockup-m_eq{suffix}.svg", x - 28 + 40, 907, f'<path fill="{color}" d="{d}"/>', "M_EQ")
    # M with EQ as a superscript, its cap line on the M's.
    # As in the brand frame, the EQ's cap line rises above the M's.
    lift = 160
    m, mx = path("M", x=-28, y=lift)
    eq, ex = path("EQ", x=mx - 28 + 40, scale=0.42, tracking=-40)
    svg(f"lockup-meq{suffix}.svg", ex - 0.42 * 28 + 0.42 * 40, 815 + lift,
        f'<path fill="{color}" d="{m}{eq}"/>', "MEQ")


lockups(INK, "")
lockups(PAPER, "-light")

# MASSIVE with EQ as a superscript: the site and README logo.
wordmark = (ROOT / "crates/massiveeq/assets/wordmark.svg").read_text()
word_d = re.search(r' d="([^"]+)"', wordmark).group(1)
word_w = float(re.search(r'width="([0-9.]+)"', wordmark).group(1))
for color, suffix in ((INK, ""), (PAPER, "-light")):
    lift = 160
    eq, ex = path("EQ", x=word_w + 60 - 0.42 * 28, scale=0.42, tracking=-40)
    body = (f'<path fill="{color}" transform="translate(0 {lift})" d="{word_d}"/>'
            f'<path fill="{color}" d="{eq}"/>')
    svg(f"lockup-massive-eq{suffix}.svg", ex - 0.42 * 28 + 0.42 * 40, 815 + lift, body, "MassiveEQ")
# The site logo is the MASSIVE wordmark alone, in the display white.
(ROOT / "site" / "logo.svg").write_text(
    f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {word_w:g} 815" role="img" shape-rendering="crispEdges">'
    f'<title>MassiveEQ</title><path fill="{PAPER}" d="{word_d}"/></svg>\n')

# The meter tile: "eq" over a 3x5 segment meter, two segments unlit.
cells = []
for row in range(5):
    for col in range(3):
        lit = not (row < 2 and col in ((0,) if row else (0, 2)))
        fill = PAPER if lit else "#6E6E6E"
        cells.append(f'<rect x="{252 + col * 30}" y="{222 + row * 30}" width="20" height="20" fill="{fill}"/>')
# "eq" spans the meter's width, top right.
k = 80 / (2 * 500 - 56 - 40)
eq, _ = path("eq", x=252 - 28 * k, y=52 - (CAP - 540) * k, scale=k, tracking=-40)
svg("tile-eq.svg", 400, 400,
    '<defs><radialGradient id="g" cx=".5" cy=".5" r=".6"><stop stop-color="#444242"/>'
    '<stop offset=".55" stop-color="#161515"/><stop offset="1" stop-color="#000"/></radialGradient></defs>'
    f'<rect width="400" height="400" fill="url(#g)"/><path fill="{PAPER}" d="{eq}"/>' + "".join(cells),
    "MassiveEQ meter")

# Web fonts: Latin subsets only.
# DotGothic16 stays in the marks, which ship as paths.
for src, out in ((sys.argv[2], "inter.woff2"), (sys.argv[3], "mono.woff2")):
    opts = subset.Options()
    opts.flavor = "woff2"
    opts.layout_features = ["kern", "liga", "tnum"]
    font = subset.load_font(src, opts)
    sub = subset.Subsetter(opts)
    sub.populate(unicodes=list(range(0x20, 0x7F)) + [0xA0, 0xB7, 0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2026, 0x2192, 0x2194, 0xD7])
    sub.subset(font)
    subset.save_font(font, ROOT / "site" / "fonts" / out, opts)
build_android_brand()
print("built", sorted(p.name for p in OUT.iterdir()))
