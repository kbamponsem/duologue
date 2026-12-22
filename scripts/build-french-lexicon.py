#!/usr/bin/env python3
"""Builds the compact French accent-restoration lexicon used after OCR.

The bundled ocrs recognition model only knows an ASCII alphabet, so accented
French letters come back as "?" (for example "r?veillait" or "p?le"). This
script turns a French frequency list into a skeleton table:

    skeleton (accented letter -> "?")   TAB   most frequent accented spelling

so "r?veillait" resolves to "réveillait" and "p?le" to "pâle" (more frequent
than "pôle" / "pèle"). Only words that contain a non-ASCII letter are kept, and
only when they occur at least MIN_COUNT times; every skeleton keeps only its
most frequent candidate.

Source: hermitdave/FrequencyWords, content/2018/fr/fr_full.txt
(frequency list derived from OpenSubtitles; check its licence before
redistributing commercially).

Usage:
    python3 scripts/build-french-lexicon.py [--source /path/to/fr_full.txt]
"""

from __future__ import annotations

import argparse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "src-tauri/resources/ocr/french-accented.txt"
DEFAULT_URL = "https://raw.githubusercontent.com/hermitdave/FrequencyWords/master/content/2018/fr/fr_full.txt"
MIN_COUNT = 5


def is_accented(word: str) -> bool:
    return any(ord(ch) > 127 for ch in word)


def skeleton(word: str) -> str:
    return "".join("?" if ord(ch) > 127 else ch for ch in word)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", help="local copy of fr_full.txt (downloaded when omitted)")
    args = parser.parse_args()

    if args.source:
        text = Path(args.source).read_text(encoding="utf-8", errors="ignore")
    else:
        with urllib.request.urlopen(DEFAULT_URL, timeout=120) as response:
            text = response.read().decode("utf-8", errors="ignore")

    best: dict[str, tuple[int, str]] = {}
    rows = 0
    for line in text.splitlines():
        parts = line.split()
        if len(parts) != 2 or not parts[0].isalpha():
            continue
        word, count_text = parts
        try:
            count = int(count_text)
        except ValueError:
            continue
        rows += 1
        if count < MIN_COUNT or not is_accented(word) or len(word) > 28:
            continue
        key = skeleton(word)
        current = best.get(key)
        if current is None or count > current[0]:
            best[key] = (count, word)

    lines = [f"{key}\t{word}" for key, (_, word) in sorted(best.items(), key=lambda item: item[1][0], reverse=True)]
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    OUTPUT.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"read {rows:,} words; wrote {len(lines):,} accented entries to {OUTPUT.relative_to(ROOT)} ({OUTPUT.stat().st_size:,} bytes)")

    samples = {"r?veillait": "réveillait", "p?le": "pâle", "arr?ta": "arrêta", "ch?vres": "chèvres", "per?a": "perça", "racont?rent": "racontèrent", "?glise": "église"}
    for key, expected in samples.items():
        found = best.get(key, (0, ""))[1]
        print(f"  {key} -> {found or '(missing)'}" + ("" if found == expected else f"  (expected {expected})"))


if __name__ == "__main__":
    main()
