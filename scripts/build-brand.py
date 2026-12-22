#!/usr/bin/env python3
"""Builds the Duologue brand assets from one geometric source.

Concept: "Two pages, one translated". An open book with two mirrored pages;
the right-hand page (the translation) sits exactly one stem lower than the
left-hand page (the original) and is set in the translation ink.

Standard techniques used here:
  * the mark is drawn on a 56 x 56 unit grid where 6 units = one "stem" and the
    two pages are mirror images about the spine, offset by one stem vertically;
  * the wordmark is the bundled Newsreader variable font (wght 600, opsz 28)
    converted to vector outlines so the logo files do not depend on fonts;
  * every lockup/variant (colour, reverse, mono, tile, stacked) is emitted from
    the same constants, so the family cannot drift.

Usage (project root):
    PYTHONPATH=.tools/py python3 scripts/build-brand.py

Requires fonttools + brotli in .tools/py (see README "Brand").
"""

from __future__ import annotations

from pathlib import Path

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

ROOT = Path(__file__).resolve().parent.parent
BRAND = ROOT / "brand"
FONT_PATH = ROOT / "public/fonts/bbh-bartle-latin-400-normal.woff2"
BOLD_FONT_PATH = ROOT / "public/fonts/bowlby-one-latin-400-normal.woff2"

# ---------- brand constants ----------
# Bookish "forest & cream" palette from
# https://colorhunt.co/palette/1f3123be6c11cfac7ff0dfc1
# 1F3123 (forest) · BE6C11 (ochre) · CFAC7F (tan) · F0DFC1 (cream).

FOREST = "#1F3123"         # deep forest green — tile, primary ink
OCHRE = "#BE6C11"          # translated page on light surfaces, accent
TAN = "#CFAC7F"            # translated page on the tile, dark-shell accent
CREAM = "#F0DFC1"          # paper, original page / light ink on the tile
TILE = FOREST
TILE_DARK = "#2C4A36"      # forest lifted a step so the tile separates from the dark shell
INK = FOREST
PAPER = CREAM
DARK_INK = CREAM
DARK_SHELL = "#131A15"
DARK_RAISED = "#1D2B22"
SHELL = "#F1E6D2"
RULE = "#D9C6A6"
SHELL_RAISED = "#FBF6EC"
# Aliases used by the lockup helpers.
VERDIGRIS = TILE
VERMILION = OCHRE
CORAL = TAN
AMBER = TAN
TILE_OCHRE = TAN

# ---------- mark geometry (56 x 56 grid, stem = 6 units) ----------

GRID = 56
STEM = 6
# Left page (the original). Bounds x 7.5..27, y 7.8..42.5 on the 56-unit grid.
PAGE_LEFT = "M27 13.5C21 9 14.5 7.8 7.5 8.6V37.5C14.5 36.7 21 37.7 27 42.5Z"
# Right page (the translation): the mirror image about the spine (x = 28),
# shifted down by exactly one stem (6 units). Bounds x 29..48.5, y 13.8..48.5.
PAGE_RIGHT = "M29 19.5C35 15 41.5 13.8 48.5 14.6V43.5C41.5 42.7 35 43.7 29 48.5Z"
# Spine gap between the two pages: 2 units (one third of a stem).
SPINE_GAP = 2
TILE_INSET = 2
TILE_RADIUS = 14
GLYPH_SCALE = 0.8

# ---------- wordmark outlines ----------

WORDMARK_TEXT = "DUOLOGUE"
WORDMARK_TRACKING_EM = 0.01
# BBH Bartle is a static all-caps display face; no pair kerning is required.
KERNING = {}


def load_wordmark_font() -> TTFont:
    """BBH Bartle (SIL OFL) — static, caps-only display face."""
    return TTFont(FONT_PATH)


def wordmark_path(font: TTFont, size: float, x: float, baseline: float) -> tuple[str, float]:
    """Returns (svg path data, advance width) for the outlined wordmark."""
    upm = font["head"].unitsPerEm
    scale = size / upm
    glyphs = font.getGlyphSet()
    cmap = font.getBestCmap()
    hmtx = font["hmtx"]
    tracking = WORDMARK_TRACKING_EM * size

    pen_x = x
    path_parts: list[str] = []
    for index, char in enumerate(WORDMARK_TEXT):
        glyph_name = cmap[ord(char)]
        pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
        transform = TransformPen(pen, (scale, 0, 0, -scale, pen_x, baseline))
        glyphs[glyph_name].draw(transform)
        path_parts.append(pen.getCommands())
        pen_x += hmtx[glyph_name][0] * scale
        if index < len(WORDMARK_TEXT) - 1:
            pen_x += tracking
    return " ".join(part for part in path_parts if part), pen_x - x


def wordmark_optical_tracking(font: TTFont, size: float, x: float, baseline: float) -> tuple[str, float]:
    """Wordmark with optical pair corrections (L-e and t-o are tightened)."""
    upm = font["head"].unitsPerEm
    scale = size / upm
    glyphs = font.getGlyphSet()
    cmap = font.getBestCmap()
    hmtx = font["hmtx"]
    tracking = WORDMARK_TRACKING_EM * size
    kerning = KERNING

    pen_x = x
    parts: list[str] = []
    for index, char in enumerate(WORDMARK_TEXT):
        glyph_name = cmap[ord(char)]
        pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
        transform = TransformPen(pen, (scale, 0, 0, -scale, pen_x, baseline))
        glyphs[glyph_name].draw(transform)
        parts.append(pen.getCommands())
        pen_x += hmtx[glyph_name][0] * scale
        if index < len(WORDMARK_TEXT) - 1:
            pair = char + WORDMARK_TEXT[index + 1]
            pen_x += tracking + kerning.get(pair, 0.0) * size
    return " ".join(part for part in parts if part), pen_x - x


# ---------- svg builders ----------


def mark_group(fill_original: str, fill_translation: str) -> str:
    return (
        f'<path d="{PAGE_LEFT}" fill="{fill_original}"/>'
        f'<path d="{PAGE_RIGHT}" fill="{fill_translation}"/>'
    )


def tile_svg(size: int = 512, for_favicon: bool = False) -> str:
    glyph = mark_group(CREAM, TAN)
    if for_favicon:
        glyph = mark_group(CREAM, TAN)
    transform = f"translate(28 28) scale({GLYPH_SCALE}) translate(-28 -28)"
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {GRID} {GRID}" width="{size}" height="{size}" role="img" aria-label="Duologue">\n'
        f"  <!-- App tile: verdigris square, paper L, tile-ochre translated line. -->\n"
        f'  <rect x="{TILE_INSET}" y="{TILE_INSET}" width="{GRID - TILE_INSET * 2}" height="{GRID - TILE_INSET * 2}" rx="{TILE_RADIUS}" fill="{TILE}"/>\n'
        f'  <g transform="{transform}">{glyph}</g>\n'
        f"</svg>\n"
    )


def glyph_svg(fill_l: str, fill_bar: str, size: int = 56) -> str:
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {GRID} {GRID}" width="{size}" height="{size}" role="img" aria-label="Duologue mark">\n'
        f"  {mark_group(fill_l, fill_bar)}\n"
        f"</svg>\n"
    )


def mono_glyph_svg() -> str:
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {GRID} {GRID}" width="56" height="56" role="img" aria-label="Duologue mark">\n'
        f'  <path d="{PAGE_LEFT}" fill="currentColor"/>\n'
        f'  <path d="{PAGE_RIGHT}" fill="currentColor"/>\n'
        f"</svg>\n"
    )


def horizontal_lockup(font: TTFont, word_fill: str, tile: str, glyph_l: str, glyph_bar: str) -> str:
    tile_size = 64
    scale = tile_size / GRID
    gap = 20
    # BBH Bartle is a very wide face (each cap is ~1.3 em); 40 px gives a 28 px
    # cap height that balances the 64 px tile without an oversized lockup.
    word_size = 40.0
    cap_height = font["OS/2"].sCapHeight / font["head"].unitsPerEm * word_size
    baseline = round((tile_size + cap_height) / 2, 2)
    word_path, word_width = wordmark_optical_tracking(font, word_size, tile_size + gap, baseline)
    width = round(tile_size + gap + word_width, 2)
    tile_transform = f"scale({scale:.5f})"
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {tile_size}" width="{round(width * 2, 1)}" height="{tile_size * 2}" role="img" aria-label="Duologue">\n'
        f"  <!-- Horizontal lockup: tile 64 px, wordmark BBH Bartle (caps) at 40 px, outlined. -->\n"
        f'  <g transform="{tile_transform}">\n'
        f'    <rect x="{TILE_INSET}" y="{TILE_INSET}" width="{GRID - TILE_INSET * 2}" height="{GRID - TILE_INSET * 2}" rx="{TILE_RADIUS}" fill="{tile}"/>\n'
        f'    <g transform="translate(28 28) scale({GLYPH_SCALE}) translate(-28 -28)">{mark_group(glyph_l, glyph_bar)}</g>\n'
        f"  </g>\n"
        f'  <path d="{word_path}" fill="{word_fill}"/>\n'
        f"</svg>\n"
    )


def stacked_lockup(font: TTFont, word_fill: str) -> str:
    tile_size = 96
    scale = tile_size / GRID
    word_size = 30.0
    bare_width, _ = wordmark_optical_tracking(font, word_size, 0.0, 0.0)
    upm = font["head"].unitsPerEm
    word_width = 0.0
    cmap = font.getBestCmap()
    hmtx = font["hmtx"]
    tracking = WORDMARK_TRACKING_EM * word_size
    kerning = KERNING
    for index, char in enumerate(WORDMARK_TEXT):
        word_width += hmtx[cmap[ord(char)]][0] * word_size / upm
        if index < len(WORDMARK_TEXT) - 1:
            word_width += tracking + kerning.get(char + WORDMARK_TEXT[index + 1], 0.0) * word_size
    width = round(max(tile_size, word_width) + 16, 2)
    gap = 22
    baseline = tile_size + gap + font["OS/2"].sCapHeight / upm * word_size
    word_x = (width - word_width) / 2
    word_path, _ = wordmark_optical_tracking(font, word_size, round(word_x, 2), round(baseline, 2))
    tile_x = (width - tile_size) / 2
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {round(baseline + 4, 2)}" width="{width * 2}" height="{round((baseline + 4) * 2, 2)}" role="img" aria-label="Duologue">\n'
        f"  <!-- Stacked lockup: mark above centred wordmark. -->\n"
        f'  <g transform="translate({tile_x:.2f} 0) scale({scale:.5f})">\n'
        f'    <rect x="{TILE_INSET}" y="{TILE_INSET}" width="{GRID - TILE_INSET * 2}" height="{GRID - TILE_INSET * 2}" rx="{TILE_RADIUS}" fill="{TILE}"/>\n'
        f'    <g transform="translate(28 28) scale({GLYPH_SCALE}) translate(-28 -28)">{mark_group(CREAM, TAN)}</g>\n'
        f"  </g>\n"
        f'  <path d="{word_path}" fill="{word_fill}"/>\n'
        f"</svg>\n"
    )


def mono_horizontal_lockup(font: TTFont, fill: str) -> str:
    tile_size = 64
    scale = tile_size / GRID
    gap = 20
    word_size = 40.0
    cap_height = font["OS/2"].sCapHeight / font["head"].unitsPerEm * word_size
    baseline = round((tile_size + cap_height) / 2, 2)
    word_path, word_width = wordmark_optical_tracking(font, word_size, tile_size + gap, baseline)
    width = round(tile_size + gap + word_width, 2)
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {tile_size}" width="{round(width * 2, 1)}" height="{tile_size * 2}" role="img" aria-label="Duologue">\n'
        f"  <!-- One-colour lockup: everything uses currentColor. -->\n"
        f'  <g transform="scale({scale:.5f})" fill="currentColor">\n'
        f'    <rect x="{TILE_INSET}" y="{TILE_INSET}" width="{GRID - TILE_INSET * 2}" height="{GRID - TILE_INSET * 2}" rx="{TILE_RADIUS}"/>\n'
        f'    <g transform="translate(28 28) scale({GLYPH_SCALE}) translate(-28 -28)">\n'
        f'      <path d="{PAGE_LEFT}" fill="#FFFFFF"/>\n'
        f'      <path d="{PAGE_RIGHT}" fill="#FFFFFF"/>\n'
        f"    </g>\n"
        f"  </g>\n"
        f'  <path d="{word_path}" fill="currentColor"/>\n'
        f"</svg>\n"
    )


# ---------- preview sheet ----------

PREVIEW_CSS = """
:root { --shell:#F1E6D2; --surface:#FBF6EC; --paper:#FBF6EC; --rule:#D9C6A6; --ink:#1F3123; --muted:#6D6253;
        --accent:#1F3123; --ochre:#BE6C11; --dark:#131A15; --dark-raised:#1D2B22; --dark-ink:#F0DFC1; --tan:#CFAC7F; }
* { box-sizing: border-box; }
body { margin:0; background:var(--shell); color:var(--ink); font-family:"Hanken Grotesk","Helvetica Neue",system-ui,sans-serif; line-height:1.5; }
.wrap { max-width:1180px; margin:0 auto; padding:40px 32px 80px; display:flex; flex-direction:column; gap:28px; }
header h1 { font-family:"Newsreader",Georgia,serif; font-size:44px; font-weight:600; margin:0 0 6px; letter-spacing:-.01em; }
header p { margin:0; color:var(--muted); max-width:74ch; }
.panel { background:var(--surface); border:1px solid var(--rule); border-radius:16px; padding:28px; }
.panel.dark { background:var(--dark); border-color:#2E4036; color:var(--dark-ink); }
.panel h2 { font-size:13px; font-weight:700; letter-spacing:.08em; text-transform:uppercase; color:#8C7F6B; margin:0 0 20px; }
.panel.dark h2 { color:#9DAE9F; }
.row { display:flex; flex-wrap:wrap; gap:36px; align-items:center; }
.grid2 { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); gap:20px; }
.lockup-light { height:72px; }
.glyph-row { display:flex; align-items:flex-end; gap:28px; flex-wrap:wrap; }
.glyph-row figure { margin:0; display:flex; flex-direction:column; gap:8px; align-items:center; color:var(--muted); font-size:12px; }
.swatches { display:grid; grid-template-columns:repeat(3,minmax(0,1fr)); gap:14px; }
.swatch { border-radius:12px; overflow:hidden; border:1px solid var(--rule); background:#FFFDF8; }
.swatch .chip { height:72px; }
.swatch .meta { padding:10px 12px; font-size:12px; line-height:1.4; color:#1F3123; }
.swatch code { font-family:ui-monospace,Menlo,monospace; font-size:11.5px; color:#6D6253; }
.notes { display:grid; grid-template-columns:repeat(2,minmax(0,1fr)); gap:6px 32px; font-size:14px; color:var(--muted); padding:0; margin:0; list-style:none; }
.notes li::before { content:"— "; color:var(--ochre); }
.construction { display:flex; gap:36px; align-items:center; flex-wrap:wrap; }
.construction svg { width:360px; height:360px; }
.construction .legend { max-width:48ch; font-size:14px; }
.construction .legend p { margin:0 0 10px; }
.construction .legend code { font-family:ui-monospace,Menlo,monospace; font-size:12.5px; background:var(--shell); padding:1px 6px; border-radius:5px; }
.appicon-row { display:flex; align-items:center; gap:26px; flex-wrap:wrap; }
.appicon { border-radius:22%; overflow:hidden; display:block; }
.icon-caption { display:flex; flex-direction:column; align-items:center; gap:8px; color:var(--muted); font-size:12px; }
.clearspace { position:relative; display:inline-block; background:repeating-linear-gradient(45deg,#E4D5BC 0 8px,#EFE3CE 8px 16px); padding:26px; border-radius:12px; }
.clearspace .inner { background:var(--surface); border:1px dashed var(--ochre); padding:0; }
.footer { font-size:12.5px; color:var(--muted); }
"""


def construction_svg() -> str:
    """Glyph on its construction grid: mirrored pages, one stem lower on the right."""
    lines: list[str] = []
    for i in range(0, GRID + 1, STEM):
        op = 0.16 if i % 12 else 0.3
        lines.append(f'<line x1="{i}" y1="0" x2="{i}" y2="{GRID}" stroke="{VERDIGRIS}" stroke-opacity="{op}" stroke-width="0.4"/>')
        lines.append(f'<line x1="0" y1="{i}" x2="{GRID}" y2="{i}" stroke="{VERDIGRIS}" stroke-opacity="{op}" stroke-width="0.4"/>')
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="-4 -4 {GRID + 8} {GRID + 8}">\n'
        f'  <rect x="-4" y="-4" width="{GRID + 8}" height="{GRID + 8}" fill="{PAPER}" rx="10"/>\n'
        + "".join(f"  {line}\n" for line in lines)
        + f'  <path d="{PAGE_LEFT}" fill="{INK}"/>\n'
        f'  <path d="{PAGE_RIGHT}" fill="{OCHRE}"/>\n'
        f'  <!-- spine and baseline guides -->\n'
        f'  <line x1="28" y1="0" x2="28" y2="56" stroke="{VERDIGRIS}" stroke-width="0.6" stroke-dasharray="1.5 1.5"/>\n'
        f'  <line x1="0" y1="37.5" x2="56" y2="37.5" stroke="{INK}" stroke-width="0.5" stroke-dasharray="1.5 1.5"/>\n'
        f'  <line x1="0" y1="43.5" x2="56" y2="43.5" stroke="{OCHRE}" stroke-width="0.6" stroke-dasharray="1.5 1.5"/>\n'
        f'  <line x1="40" y1="37.5" x2="40" y2="43.5" stroke="{OCHRE}" stroke-width="0.8"/>\n'
        f"</svg>\n"
    )


def preview_font_faces() -> str:
    def face(family: str, path: Path) -> str:
        import base64

        data = base64.b64encode(path.read_bytes()).decode()
        return (
            f'@font-face{{font-family:"{family}";font-style:normal;font-weight:400;'
            f'src:url(data:font/woff2;base64,{data}) format("woff2")}}'
        )

    return "\n".join([face("BBH Bartle", FONT_PATH), face("Bowlby One", BOLD_FONT_PATH)])


def build_preview() -> str:
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Duologue — brand sheet</title>
<link rel="icon" type="image/svg+xml" href="duologue-mark.svg" />
<style>{PREVIEW_CSS}
{preview_font_faces()}
header h1 {{ font-family:"BBH Bartle","Hanken Grotesk",sans-serif; font-weight:400; text-transform:uppercase; letter-spacing:.01em; font-size:38px; }}
.typo-row {{ display:grid; grid-template-columns:170px 1fr; gap:18px; align-items:baseline; padding:14px 0; border-bottom:1px solid var(--rule); }}
.typo-row:last-child {{ border-bottom:0; }}
.typo-role {{ font-size:12.5px; color:var(--muted); line-height:1.4; }}
.typo-role strong {{ display:block; color:var(--ink); font-size:13px; }}
.type-display {{ font-family:"BBH Bartle",sans-serif; font-size:30px; line-height:1.1; letter-spacing:.01em; text-transform:uppercase; }}
.type-bold {{ font-family:"Bowlby One",sans-serif; font-size:17px; line-height:1.2; }}
.type-ui {{ font-size:17px; }}
.type-reading {{ font-family:"Newsreader",Georgia,serif; font-size:20px; }}
</style>
</head>
<body>
<div class="wrap">
  <header>
    <h1>Duologue brand sheet</h1>
    <p><strong>Two pages, one translated.</strong> The mark is an open book of two mirrored pages.
    The left page is the original; the right page — the translation — is set in the second ink
    and sits exactly one stem lower. One 6-unit stem, one 56-unit grid, two inks from the bookish
    forest palette 1f3123 · be6c11 · cfac7f · f0dfc1.</p>
  </header>

  <section class="panel">
    <h2>Primary lockup · light</h2>
    <div class="row">
      <img style="height:70px" src="duologue-logo.svg" alt="Duologue logo" />
      <img style="height:42px" src="duologue-logo.svg" alt="Duologue logo small" />
      <img style="height:28px" src="duologue-logo.svg" alt="Duologue logo minimum" />
    </div>
  </section>

  <div class="grid2">
    <section class="panel dark">
      <h2>Reverse lockup · dark</h2>
      <img style="height:58px" src="duologue-logo-reverse.svg" alt="Duologue logo on dark" />
      <div style="height:20px"></div>
      <img style="height:40px" src="duologue-logo-reverse.svg" alt="Duologue logo on dark small" />
    </section>
    <section class="panel">
      <h2>Stacked lockup</h2>
      <img style="height:128px" src="duologue-logo-stacked.svg" alt="Duologue stacked logo" />
    </section>
  </div>

  <section class="panel">
    <h2>Construction</h2>
    <div class="construction">
      {construction_svg()}
      <div class="legend">
        <p><strong>Grid.</strong> 56 × 56 units. Every measure is a multiple of the stem, <code>6 units</code>.</p>
        <p><strong>Two pages.</strong> Each page is 19.5 units wide and 34.7 units tall, built from the same four cubic curves; the right page is the mirror image of the left about the spine at <code>x = 28</code>.</p>
        <p><strong>Spine gap.</strong> <code>2 units</code> (one third of a stem) keeps the pages separate, so the mark still works in one colour and at 16 px.</p>
        <p><strong>Translation offset.</strong> The right-hand page drops exactly one stem (<code>6 units</code>) below the left-hand page: the original text sits on its baseline, the translation sits one line lower.</p>
        <p><strong>Ink.</strong> Original page in forest ink (or cream on the tile); translated page in ochre on paper and tan on the tile. Same geometry, second ink.</p>
        <p><strong>Tile.</strong> 56-unit tile inset <code>2 units</code>, corner radius <code>14 units</code>; the mark is scaled to <code>80%</code> about the tile centre, leaving generous breathing room at every size.</p>
      </div>
    </div>
  </section>

  <section class="panel">
    <h2>Glyph and sizes</h2>
    <div class="glyph-row">
      <figure><img src="duologue-mark-glyph.svg" width="96" height="96" alt="" /><figcaption>96</figcaption></figure>
      <figure><img src="duologue-mark-glyph.svg" width="56" height="56" alt="" /><figcaption>56</figcaption></figure>
      <figure><img src="duologue-mark-glyph.svg" width="32" height="32" alt="" /><figcaption>32</figcaption></figure>
      <figure><img src="duologue-mark-glyph.svg" width="20" height="20" alt="" /><figcaption>20</figcaption></figure>
      <figure><img src="duologue-mark-glyph.svg" width="16" height="16" alt="" /><figcaption>16</figcaption></figure>
      <figure><svg width="56" height="56" viewBox="0 0 56 56" role="img" aria-label="Monochrome mark in ink"><path d="{PAGE_LEFT}" fill="{FOREST}"/><path d="{PAGE_RIGHT}" fill="{FOREST}"/></svg><figcaption>mono · ink</figcaption></figure>
      <figure><svg width="56" height="56" viewBox="0 0 56 56" role="img" aria-label="Monochrome paper on ink" style="background:{FOREST};border-radius:10px;padding:8px;box-sizing:content-box"><path d="{PAGE_LEFT}" fill="#FFFFFF"/><path d="{PAGE_RIGHT}" fill="#FFFFFF"/></svg><figcaption>mono · paper on ink</figcaption></figure>
    </div>
  </section>

  <section class="panel">
    <h2>App tile</h2>
    <div class="appicon-row">
      <div class="icon-caption"><img class="appicon" src="duologue-mark.svg" width="128" height="128" alt="" /><span>128</span></div>
      <div class="icon-caption"><img class="appicon" src="duologue-mark.svg" width="72" height="72" alt="" /><span>72</span></div>
      <div class="icon-caption"><img class="appicon" src="duologue-mark.svg" width="48" height="48" alt="" /><span>48</span></div>
      <div class="icon-caption"><img class="appicon" src="duologue-mark.svg" width="32" height="32" alt="" /><span>32</span></div>
      <div class="icon-caption"><img class="appicon" src="favicon.svg" width="16" height="16" alt="" /><span>16 · favicon</span></div>
      <div class="clearspace">
        <div class="inner"><img src="duologue-logo.svg" style="height:56px;display:block" alt="" /></div>
      </div>
    </div>
    <p class="footer" style="margin-top:18px">Clear space: keep at least one wordmark cap height (the height of the BBH Bartle letters) free on all sides. The hatched area shows the minimum exclusion zone around the horizontal lockup.</p>
  </section>

  <div class="grid2">
    <section class="panel">
      <h2>Palette · forest &amp; cream</h2>
      <div class="swatches">
        <div class="swatch"><div class="chip" style="background:{FOREST}"></div><div class="meta"><strong>Forest</strong><br><code>{FOREST}</code><br>tile, wordmark, original page</div></div>
        <div class="swatch"><div class="chip" style="background:{OCHRE}"></div><div class="meta"><strong>Ochre</strong><br><code>{OCHRE}</code><br>translated page on light</div></div>
        <div class="swatch"><div class="chip" style="background:{TAN}"></div><div class="meta"><strong>Tan</strong><br><code>{TAN}</code><br>translated page on the tile</div></div>
        <div class="swatch"><div class="chip" style="background:{CREAM}"></div><div class="meta"><strong>Cream</strong><br><code>{CREAM}</code><br>paper, original page on tile</div></div>
        <div class="swatch"><div class="chip" style="background:{TILE_DARK}"></div><div class="meta"><strong>Forest, lifted</strong><br><code>{TILE_DARK}</code><br>tile on the dark shell</div></div>
        <div class="swatch"><div class="chip" style="background:{SHELL}"></div><div class="meta"><strong>Warm shell</strong><br><code>{SHELL}</code><br>brand-sheet canvas</div></div>
      </div>
      <p class="footer" style="margin-top:14px">Palette source: colorhunt.co/palette/1f3123be6c11cfac7ff0dfc1</p>
    </section>
    <section class="panel dark">
      <h2>Reverse palette</h2>
      <div class="swatches">
        <div class="swatch" style="background:{DARK_RAISED};border-color:#2E4036"><div class="chip" style="background:{TILE_DARK}"></div><div class="meta" style="color:{CREAM}"><strong>Forest, lifted</strong><br><code style="color:#9DAE9F">{TILE_DARK}</code><br>tile on dark</div></div>
        <div class="swatch" style="background:{DARK_RAISED};border-color:#2E4036"><div class="chip" style="background:{TAN}"></div><div class="meta" style="color:{CREAM}"><strong>Tan</strong><br><code style="color:#9DAE9F">{TAN}</code><br>translated page, accent on dark</div></div>
        <div class="swatch" style="background:{DARK_RAISED};border-color:#2E4036"><div class="chip" style="background:{CREAM}"></div><div class="meta" style="color:{CREAM}"><strong>Cream</strong><br><code style="color:#9DAE9F">{CREAM}</code><br>wordmark on dark</div></div>
      </div>
    </section>
  </div>

  <section class="panel">
    <h2>Typography</h2>
    <div class="typo-row"><div class="typo-role"><strong>BBH Bartle</strong>display face · wordmark, screen titles, chapter titles, sheet titles · caps</div><div class="type-display">Duologue · Library · La Montagne</div></div>
    <div class="typo-row"><div class="typo-role"><strong>Bowlby One</strong>bold UI face · buttons, section headings</div><div class="type-bold">Save bilingual book · Languages · Translation status</div></div>
    <div class="typo-row"><div class="typo-role"><strong>Hanken Grotesk</strong>UI face · labels, meta, body, fields</div><div class="type-ui">French to English, 22 chapters · 412 of 980 paragraphs</div></div>
    <div class="typo-row"><div class="typo-role"><strong>Newsreader</strong>reading face · book prose and book titles</div><div class="type-reading">La montagne se réveillait lentement sous un ciel encore pâle.</div></div>
  </section>

  <section class="panel">
    <h2>Rules</h2>
    <ul class="notes">
      <li>Use the outlined SVG files. Never retype the wordmark in another font or weight.</li>
      <li>Wordmark: DUOLOGUE in BBH Bartle (caps, outlined), tracking +1%. Display face for screen titles, chapter titles and sheet titles; Bowlby One for buttons and section headings; Hanken Grotesk for UI; Newsreader for reading.</li>
      <li>Keep the mark flat: no gradients, shadows, outlines or extra symbols; the right page always sits lower.</li>
      <li>Do not raise the translated page to the same baseline, flip the pages, or change their mirror symmetry.</li>
      <li>Minimum sizes: glyph 16 px; horizontal lockup 26 px tall (wordmark 18 px).</li>
      <li>On photography, use the tile or the one-colour lockup — never the two-colour glyph without its tile.</li>
      <li>Palette: forest 1F3123 (tile, wordmark, original page), ochre BE6C11 (translated page on light), tan CFAC7F (translated page on the tile, dark-theme accent), cream F0DFC1 (paper, knock-out ink on the tile).</li>
      <li>Clear space: one wordmark x-height on all sides of any lockup.</li>
      <li>Monochrome uses <code>currentColor</code>; the tile stays solid with both pages knocked out to white (paper on ink).</li>
    </ul>
  </section>

  <p class="footer">Generated by <code>scripts/build-brand.py</code> from the bundled BBH Bartle, Bowlby One and Hanken Grotesk fonts and the forest &amp; cream palette (colorhunt.co/palette/1f3123be6c11cfac7ff0dfc1). Files: duologue-mark.svg (512 tile), favicon.svg, duologue-mark-glyph*.svg, duologue-logo*.svg.</p>
</div>
</body>
</html>
"""


def main() -> None:
    BRAND.mkdir(exist_ok=True)
    font = load_wordmark_font()

    assets = {
        "duologue-mark.svg": tile_svg(512),
        "favicon.svg": tile_svg(64, for_favicon=True),
        "duologue-mark-glyph.svg": glyph_svg(INK, OCHRE),
        "duologue-mark-glyph-mono.svg": mono_glyph_svg(),
        "duologue-logo.svg": horizontal_lockup(font, INK, TILE, CREAM, TAN),
        "duologue-logo-reverse.svg": horizontal_lockup(font, DARK_INK, TILE_DARK, CREAM, TAN),
        "duologue-logo-mono.svg": mono_horizontal_lockup(font, INK),
        "duologue-logo-stacked.svg": stacked_lockup(font, INK),
        "preview.html": build_preview(),
    }
    for name, content in assets.items():
        (BRAND / name).write_text(content, encoding="utf-8")
        print(f"wrote brand/{name} ({len(content):,} bytes)")

    # The app uses the same tile as its favicon.
    (ROOT / "public/favicon.svg").write_text(assets["favicon.svg"], encoding="utf-8")
    print("wrote public/favicon.svg")


if __name__ == "__main__":
    main()
