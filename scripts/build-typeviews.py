#!/usr/bin/env python3
"""Builds the two typography experiment views for the Duologue brand.

The three Google Fonts (Oi, Bowlby One, BBH Bartle, all SIL OFL) are tried for
the main bold/display parts while Hanken Grotesk stays the UI face and
Newsreader stays the reading face. Fonts are embedded as data URIs so the
views are self-contained.

    View A - Oi leads: wordmark, screen titles, chapter titles and sheet
              titles in Oi; section headings and buttons in Bowlby One.
    View B - BBH Bartle leads: wordmark (set in caps), screen titles and
              chapter titles in BBH Bartle; section headings and buttons in
              Bowlby One.

Usage:  python3 scripts/build-typeviews.py
Output: brand/type-view-a.html, brand/type-view-b.html, brand/type-compare.html
"""

from __future__ import annotations

import base64
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BRAND = ROOT / "brand"
FONTS = ROOT / "public/fonts"

FOREST = "#1F3123"
OCHRE = "#BE6C11"
TAN = "#CFAC7F"
CREAM = "#F0DFC1"
SHELL = "#F1E6D2"
SURFACE = "#FBF6EC"
RULE = "#D9C6A6"
MUTED = "#6D6253"
TILE_DARK = "#2C4A36"

PAGE_LEFT = "M27 13.5C21 9 14.5 7.8 7.5 8.6V37.5C14.5 36.7 21 37.7 27 42.5Z"
PAGE_RIGHT = "M29 19.5C35 15 41.5 13.8 48.5 14.6V43.5C41.5 42.7 35 43.7 29 48.5Z"


def font_face(family: str, filename: str, weight: str = "400") -> str:
    data = base64.b64encode((FONTS / filename).read_bytes()).decode()
    return (
        f'@font-face{{font-family:"{family}";font-style:normal;font-weight:{weight};'
        f'src:url(data:font/woff2;base64,{data}) format("woff2")}}'
    )


def mark(size: int = 30) -> str:
    return (
        f'<svg class="mark" width="{size}" height="{size}" viewBox="0 0 56 56" aria-hidden="true">'
        f'<rect x="2" y="2" width="52" height="52" rx="14" fill="{FOREST}"/>'
        f'<g transform="translate(28 28) scale(.8) translate(-28 -28)">'
        f'<path d="{PAGE_LEFT}" fill="{CREAM}"/><path d="{PAGE_RIGHT}" fill="{TAN}"/></g></svg>'
    )


def view_html(view: str) -> str:
    display = "Oi" if view == "a" else "BBH Bartle"
    title = "View A · Oi leads" if view == "a" else "View B · BBH Bartle leads"
    if view == "a":
        description = (
            "Wordmark, screen titles, chapter titles and sheet titles in <strong>Oi</strong>; "
            "section headings and buttons in <strong>Bowlby One</strong>. "
        )
    else:
        description = (
            "Wordmark (caps), screen titles, chapter titles and sheet titles in "
            "<strong>BBH Bartle</strong>; section headings and buttons in <strong>Bowlby One</strong>. "
        )
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Duologue typography — {title}</title>
<style>
{font_face("Newsreader", "newsreader-latin-standard-normal.woff2", "200 800")}
{font_face("Hanken Grotesk", "hanken-grotesk-latin-wght-normal.woff2", "100 900")}
{font_face("Oi", "oi-latin-400-normal.woff2")}
{font_face("Bowlby One", "bowlby-one-latin-400-normal.woff2")}
{font_face("BBH Bartle", "bbh-bartle-latin-400-normal.woff2")}

:root {{
  --display: "{display}";
  --bold: "Bowlby One";
  --ui: "Hanken Grotesk", "Helvetica Neue", system-ui, sans-serif;
  --serif: "Newsreader", Georgia, serif;
  --mono: ui-monospace, Menlo, monospace;
}}
* {{ box-sizing: border-box; }}
html, body {{ margin: 0; }}
body {{ background: {SHELL}; color: {FOREST}; font-family: var(--ui); font-size: 14px; line-height: 1.5; -webkit-font-smoothing: antialiased; }}

.banner {{ padding: 14px 22px; background: {FOREST}; color: {CREAM}; font-size: 12.5px; line-height: 1.45; }}
.banner strong {{ font-family: var(--bold); font-weight: 400; letter-spacing: .01em; }}
.banner code {{ font-family: var(--mono); font-size: 11.5px; background: rgba(255,255,255,.12); padding: 1px 5px; border-radius: 4px; }}

.topbar {{ display: flex; align-items: center; justify-content: space-between; gap: 14px; padding: 12px 22px; background: {SURFACE}; border-bottom: 1px solid {RULE}; }}
.wordmark {{ display: inline-flex; align-items: center; gap: 9px; font-family: var(--display); font-weight: 400; font-size: 27px; line-height: 1; letter-spacing: 0; text-transform: {'none' if view == 'a' else 'uppercase'}; color: {FOREST}; }}
.view-b .wordmark, .view-b .screen-title, .view-b .chapter-title, .view-b .sheet-title {{ letter-spacing: .01em; }}
.top-dests {{ display: flex; gap: 18px; font-size: 13.5px; color: {MUTED}; }}
.top-dests .current {{ color: {FOREST}; font-weight: 650; text-decoration: underline; text-underline-offset: 4px; text-decoration-color: {OCHRE}; }}
.top-action {{ font-size: 13px; color: {MUTED}; }}

.wrap {{ max-width: 900px; margin: 0 auto; padding: 24px 22px 40px; display: flex; flex-direction: column; gap: 26px; }}
.screen-title {{ font-family: var(--display); font-weight: 400; font-size: 40px; line-height: 1.05; margin: 0; color: {FOREST}; }}
.screen-title small {{ font-family: var(--ui); font-weight: 400; font-size: 14px; color: {MUTED}; margin-left: 10px; letter-spacing: 0; text-transform: none; display: inline-block; vertical-align: middle; }}
.lead {{ color: {MUTED}; font-size: 13.5px; margin: 6px 0 0; }}

.section-head {{ display: flex; align-items: baseline; justify-content: space-between; gap: 12px; border-bottom: 1px solid {RULE}; padding-bottom: 8px; margin-bottom: 12px; }}
.section-head h2 {{ font-family: var(--bold); font-weight: 400; font-size: 15px; margin: 0; letter-spacing: .01em; }}
.section-head span {{ font-size: 12.5px; color: {MUTED}; }}

.row {{ display: flex; align-items: center; gap: 16px; flex-wrap: wrap; }}
.btn {{ display: inline-flex; align-items: center; justify-content: center; min-height: 40px; padding: 0 16px; border-radius: 12px; border: 1px solid {RULE}; background: {SURFACE}; color: {FOREST}; font-family: var(--bold); font-size: 12.5px; font-weight: 400; letter-spacing: .015em; }}
.btn.primary {{ background: {FOREST}; border-color: {FOREST}; color: {CREAM}; }}
.btn.quiet {{ border-color: transparent; background: transparent; color: {OCHRE}; padding: 0 8px; }}
.btn.danger {{ border-color: transparent; background: transparent; color: #A4361B; padding: 0 8px; }}

.book {{ display: flex; gap: 14px; align-items: flex-start; padding: 14px 0; border-bottom: 1px solid {RULE}; }}
.cover {{ width: 54px; height: 78px; flex-shrink: 0; border-radius: 3px; background: {FOREST}; color: {CREAM}; border: 1px solid {FOREST}; display: flex; align-items: center; justify-content: center; text-align: center; padding: 6px; font-family: var(--serif); font-size: 11px; line-height: 1.15; }}
.book h3 {{ font-family: var(--serif); font-weight: 500; font-size: 18px; margin: 0 0 2px; }}
.book p {{ margin: 0; font-size: 12.5px; color: {MUTED}; }}
.progress {{ height: 3px; border-radius: 2px; background: {RULE}; margin-top: 7px; max-width: 320px; overflow: hidden; }}
.progress span {{ display: block; height: 100%; width: 62%; background: {OCHRE}; }}

.paper {{ background: {CREAM}; border-radius: 18px; padding: 30px 34px 28px; }}
.paper .running {{ font-size: 12.5px; color: {MUTED}; margin: 0 0 4px; }}
.chapter-title {{ font-family: var(--display); font-weight: 400; font-size: 34px; line-height: 1.1; margin: 0 0 8px; color: {FOREST}; text-transform: {'none' if view == 'a' else 'uppercase'}; }}
.rule {{ height: 1px; background: {RULE}; margin: 12px 0 18px; }}
.prose {{ font-family: var(--serif); font-size: 18px; line-height: 1.6; margin: 0 0 6px; color: {FOREST}; }}
.prose.translated {{ color: {OCHRE}; padding-left: 18px; margin-bottom: 18px; }}

.sheet {{ background: {SURFACE}; border: 1px solid {RULE}; border-radius: 16px; padding: 20px 22px; }}
.sheet-title {{ font-family: var(--display); font-weight: 400; font-size: 24px; line-height: 1.1; margin: 0 0 14px; text-transform: {'none' if view == 'a' else 'uppercase'}; }}
.fields {{ display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin-bottom: 14px; }}
.field span {{ display: block; font-size: 12px; color: {MUTED}; margin-bottom: 4px; }}
.field div {{ height: 38px; border: 1px solid {RULE}; border-radius: 10px; background: #FFFDF8; display: flex; align-items: center; padding: 0 11px; font-size: 13.5px; }}
.actions {{ display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }}
.caption {{ font-size: 12px; color: {MUTED}; margin: 8px 0 0; }}
.note {{ font-size: 12px; color: {MUTED}; margin: 0; }}
</style>
</head>
<body class="view-{view}">
<div class="banner"><strong>{title}.</strong> {description}Hanken Grotesk stays the UI face and Newsreader the reading face. <code>brand/type-compare.html</code> shows both views side by side.</div>

<header class="topbar">
  <span class="wordmark">{mark(30)}Duologue</span>
  <nav class="top-dests"><span class="current">Library</span><span>Reading</span></nav>
  <span class="top-action">Setup</span>
</header>

<div class="wrap">
  <section>
    <h1 class="screen-title">Library <small>2 books</small></h1>
    <p class="lead">Import a book or a photo of a page, then read it side by side in two languages.</p>
  </section>

  <section>
    <div class="section-head"><h2>Your books</h2><span>2 books</span></div>
    <div class="row" style="padding-bottom: 12px">
      <strong style="font-size: 14px">Add a book</strong>
      <span class="btn quiet" style="min-height: 28px; padding: 0">Choose file</span>
      <span class="btn quiet" style="min-height: 28px; padding: 0">Capture a physical book</span>
    </div>
    <div class="book">
      <div class="cover">La Montagne</div>
      <div>
        <h3>La Montagne</h3>
        <p>French to English, 3 chapters</p>
        <div class="progress"><span></span></div>
        <p style="margin-top: 5px">Chapter 1 of 3, 62 percent translated</p>
      </div>
    </div>
    <div class="book">
      <div class="cover">Lettres de mon moulin</div>
      <div>
        <h3>Lettres de mon moulin</h3>
        <p>Alphonse Daudet, French to English, 2 chapters</p>
        <p style="margin-top: 5px; color: #2E6B3F; font-weight: 600">Translated</p>
      </div>
    </div>
  </section>

  <section>
    <div class="section-head"><h2>Reading preview</h2><span>Both · Aa · Contents</span></div>
    <div class="paper">
      <p class="running">French, translated into English</p>
      <div class="chapter-title">La Montagne</div>
      <div class="rule"></div>
      <p class="prose">La montagne se réveillait lentement sous un ciel encore pâle. Les premiers randonneurs suivaient le sentier qui montait vers le refuge.</p>
      <p class="prose translated">The mountain was slowly waking under a still pale sky. The first hikers followed the trail that climbed toward the refuge.</p>
      <p class="prose">Le guide s'arrêta pour montrer un aigle qui tournait au-dessus de la vallée.</p>
      <p class="prose translated">The guide stopped to show an eagle circling above the valley.</p>
    </div>
    <p class="caption">Chapter titles use the display face; the prose itself stays Newsreader so reading remains comfortable.</p>
  </section>

  <section class="sheet">
    <h2 class="sheet-title">Setup</h2>
    <div class="section-head"><h2>Languages</h2><span>Book language · Translate into</span></div>
    <div class="fields">
      <label class="field"><span>Book language</span><div>French</div></label>
      <label class="field"><span>Translate into</span><div>English</div></label>
    </div>
    <div class="actions">
      <span class="btn primary">Save bilingual book</span>
      <span class="btn">Pause</span>
      <span class="btn quiet">Translate everything again</span>
      <span class="btn danger">Stop translating</span>
    </div>
    <p class="note" style="margin-top: 12px">Buttons and section headings use Bowlby One in both views; sheet titles use the display face.</p>
  </section>
</div>
</body>
</html>
"""


def compare_html() -> str:
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Duologue typography — compare two views</title>
<style>
html, body {{ margin: 0; height: 100%; background: {SHELL}; font-family: "Hanken Grotesk", system-ui, sans-serif; }}
.compare {{ display: grid; grid-template-columns: 1fr 1fr; height: 100vh; gap: 0; }}
.frame {{ display: flex; flex-direction: column; min-width: 0; border-right: 1px solid {RULE}; }}
.frame:last-child {{ border-right: 0; }}
.frame iframe {{ flex: 1; width: 100%; border: 0; background: {SHELL}; }}
</style>
</head>
<body>
<div class="compare">
  <div class="frame"><iframe src="type-view-a.html" title="View A: Oi leads"></iframe></div>
  <div class="frame"><iframe src="type-view-b.html" title="View B: BBH Bartle leads"></iframe></div>
</div>
</body>
</html>
"""


def main() -> None:
    (BRAND / "type-view-a.html").write_text(view_html("a"), encoding="utf-8")
    (BRAND / "type-view-b.html").write_text(view_html("b"), encoding="utf-8")
    (BRAND / "type-compare.html").write_text(compare_html(), encoding="utf-8")
    for name in ("type-view-a.html", "type-view-b.html", "type-compare.html"):
        print(f"wrote brand/{name} ({(BRAND / name).stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
