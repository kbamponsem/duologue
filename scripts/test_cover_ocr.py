#!/usr/bin/env python3
"""Batch test runner for the cover OCR pipeline.

Runs `extract_cover_text` over a folder of cover photos and prints a per-image
summary: ROI detection source, winning preprocessing variant/PSM, average line
confidence and the recognised lines.

Examples
--------
    # System Tesseract with its default tessdata (needs `fra.traineddata`)
    python scripts/test_cover_ocr.py ~/Pictures/covers

    # Recommended: accent-aware tessdata_best French model
    python scripts/test_cover_ocr.py ~/Pictures/covers \
        --tessdata-dir ~/tessdata_best --debug-root debug/covers

    # Only the first 5 photos, plus a JSON report
    python scripts/test_cover_ocr.py photos --limit 5 --json-out report.json
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path
from typing import List, Optional, Sequence

# Allow running from any directory: make the sibling module importable.
sys.path.insert(0, str(Path(__file__).resolve().parent))

from cover_ocr import extract_cover_text  # noqa: E402

IMAGE_EXTENSIONS = {".jpg", ".jpeg", ".png", ".webp", ".bmp", ".tif", ".tiff"}


def collect_images(folder: Path, limit: Optional[int]) -> List[Path]:
    files = sorted(
        p for p in folder.iterdir()
        if p.is_file() and p.suffix.lower() in IMAGE_EXTENSIONS
    )
    return files[:limit] if limit else files


def print_result(index: int, total: int, path: Path, elapsed_ms: int, result: dict) -> None:
    roi = result["roi"]
    roi_label = roi["source"] if roi["found"] else "full image fallback"
    print(f"[{index}/{total}] {path.name}")
    print(
        f"  roi: {roi_label} | variant: {result['variant']} | psm: {result['psm']} | "
        f"mean confidence: {result['mean_confidence']} | lines: {len(result['lines'])} | "
        f"{elapsed_ms} ms"
    )
    if result["lines"]:
        for line in result["lines"]:
            print(f"    {line['confidence']:5.1f}  {line['text']}")
    else:
        print("    (no readable text)")
    print()


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Run cover OCR over a folder of photos.")
    parser.add_argument("folder", help="folder containing cover photos")
    parser.add_argument("--lang", default="fra", help="Tesseract language(s), default fra")
    parser.add_argument(
        "--tessdata-dir",
        default=os.environ.get("COVER_OCR_TESSDATA"),
        help="folder with accent-aware traineddata (e.g. tessdata_best)",
    )
    parser.add_argument("--limit", type=int, default=None, help="only test the first N images")
    parser.add_argument("--debug-root", default=None,
                        help="save intermediate images for every photo under this folder")
    parser.add_argument("--lexicon", default=None,
                        help="optional unaccented<TAB>accented lexicon for post-processing")
    parser.add_argument("--json-out", default=None, help="write all results to this JSON file")
    args = parser.parse_args(argv)

    folder = Path(args.folder).expanduser().resolve()
    if not folder.is_dir():
        print(f"Not a folder: {folder}", file=sys.stderr)
        return 2
    images = collect_images(folder, args.limit)
    if not images:
        print(f"No images found in {folder} (looked for {', '.join(sorted(IMAGE_EXTENSIONS))})")
        return 1

    all_results = []
    failures = 0
    for i, path in enumerate(images, start=1):
        debug_dir = None
        if args.debug_root:
            debug_dir = str(Path(args.debug_root).expanduser() / path.stem)
        started = time.time()
        try:
            result = extract_cover_text(
                str(path),
                lang=args.lang,
                tessdata_dir=args.tessdata_dir,
                debug_dir=debug_dir,
                lexicon_path=args.lexicon,
            )
            elapsed_ms = int((time.time() - started) * 1000)
            print_result(i, len(images), path, elapsed_ms, result)
            all_results.append(result)
        except Exception as error:  # keep batch running when one photo fails
            failures += 1
            print(f"[{i}/{len(images)}] {path.name}\n  ERROR: {error}\n")

    if args.json_out:
        Path(args.json_out).write_text(json.dumps(all_results, ensure_ascii=False, indent=2),
                                       encoding="utf-8")
        print(f"Wrote {args.json_out}")
    print(f"Done: {len(images) - failures}/{len(images)} photos processed.")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
