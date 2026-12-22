#!/usr/bin/env python3
"""Book-cover OCR pipeline for handheld smartphone photos.

Dependencies: OpenCV (`opencv-python-headless`), NumPy, and the Tesseract 5
binary with the French model (`fra`, preferably from `tessdata_best`).

Assumptions about the input photo
---------------------------------
* The cover is the largest roughly rectangular, bright/paper-like object near
  the centre of the frame (a book held in one hand). It fills roughly 15-85 %
  of the frame; the hand, floor, furniture and couch may surround it.
* The photo can be tilted (perspective) and lit unevenly indoors.
* Covers may mix dark text on a light ground with light text on a coloured band
  (for example red), so no single global binary threshold is enough.
* If no reliable cover quadrilateral is found the pipeline falls back to the
  full image rather than failing.

Usage as a module
-----------------
    from cover_ocr import extract_cover_text
    result = extract_cover_text("cover.jpg", debug_dir="debug/cover")

Usage from the command line
---------------------------
    python cover_ocr.py cover.jpg --debug-dir debug/cover

Returned dictionary keys
------------------------
    image, roi, variant, psm, text, lines, mean_confidence, candidates
where `lines` is a list of
    {"text": str, "confidence": float, "bbox": [x0, y0, x1, y1]}
and `candidates` records every variant/PSM that was tried with its score.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import unicodedata
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple

import cv2
import numpy as np

# ---------------------------------------------------------------------------
# Parameters (tuned on photos of paperbacks held in one hand)
# ---------------------------------------------------------------------------

# ROI detection runs on a downscaled copy so GrabCut takes about a second and
# does not depend on the phone's megapixel count.
ROI_MAX_SIDE = 1000

# GrabCut is seeded with a rectangle covering the middle of the frame: a held
# book almost always sits there. 18 % side margin leaves room for the hand.
ROI_RECT = (0.18, 0.10, 0.64, 0.82)  # x, y, width, height as fractions

# A valid cover quadrilateral must cover a sensible part of the photo, be
# portrait/square-ish (a book, not a table edge) and be mostly filled by the
# colour mask (rectangularity = contour area / bounding box area).
ROI_MIN_AREA_FRACTION = 0.06
ROI_MAX_AREA_FRACTION = 0.92
ROI_ASPECT_RANGE = (0.40, 1.35)  # width / height
ROI_MIN_RECTANGULARITY = 0.55
ROI_PADDING = 0.015  # grow the quad 1.5 % away from its centre before warping

# Perspective-corrected covers are resized to this long side. 2200 px keeps
# small serif text sharp; images smaller than that are upscaled (at most 2x)
# with cubic interpolation, as small cover text loses accuracy below ~1500 px.
OCR_TARGET_SIDE = 2100
OCR_MAX_UPSCALE = 2.0

# Tesseract page segmentation modes compared by the pipeline:
#   6  = assume one uniform block of text (book cover / page block)
#   11 = sparse text, find as much text as possible (mixed layouts)
OCR_PSMS = (6, 11)

# Line acceptance thresholds used when scoring a candidate result.
MIN_LINE_CONFIDENCE = 35.0
MIN_LINE_LETTERS = 2
MIN_LETTER_RATIO = 0.55

# ---------------------------------------------------------------------------
# French post-processing resources
# ---------------------------------------------------------------------------

# Conservative accent fixes for words whose unaccented spelling is not a
# normal French word. Words that are valid WITHOUT an accent (a, ou, des,
# raconte, conte, cote, ...) are deliberately NOT corrected because only a
# language model could tell "raconte" (present) from "raconté" (participle);
# a blind replacement would create errors.
COMMON_UNACCENTED = {
    "a", "as", "ou", "des", "les", "mes", "tes", "ses", "ces", "de", "le",
    "la", "ma", "ta", "sa", "que", "qui", "ne", "se", "me", "te", "ce", "sur",
    "sous", "dans", "sans", "avec", "pour", "par", "pas", "plus", "moins",
    "raconte", "racontent", "conte", "cote", "cotes", "livre", "livres", "page",
    "pages", "titre", "fille", "histoire", "esclavage", "christiane", "taubira",
}

# word (unaccented, lowercase) -> correct accented spelling.
ACCENT_FIXES = {
    "etre": "être", "ecole": "école", "ecoles": "écoles", "eleve": "élève",
    "eleves": "élèves", "etude": "étude", "etudes": "études", "etudiant": "étudiant",
    "etudiante": "étudiante", "etudiants": "étudiants", "ecrire": "écrire",
    "ecrit": "écrit", "ecrite": "écrite", "ecrits": "écrits", "ecrivain": "écrivain",
    "ete": "été", "etait": "était", "etaient": "étaient", "etre": "être",
    "meme": "même", "memes": "mêmes", "tres": "très", "apres": "après",
    "deja": "déjà", "voila": "voilà", "voici": "voici", "francais": "français",
    "francaise": "française", "francaises": "françaises", "france": "France",
    "connaitre": "connaître", "connait": "connaît", "connaissent": "connaissent",
    "naitre": "naître", "nait": "naît", "paraitre": "paraître", "parait": "paraît",
    "maitre": "maître", "maitres": "maîtres", "fenetre": "fenêtre",
    "chateau": "château", "chateaux": "châteaux", "gateau": "gâteau",
    "tete": "tête", "tetes": "têtes", "fete": "fête", "fetes": "fêtes",
    "bete": "bête", "betes": "bêtes", "foret": "forêt", "interet": "intérêt",
    "interets": "intérêts", "prefere": "préfère", "preferer": "préférer",
    "premier": "premier", "premiere": "première", "premiers": "premiers",
    "premieres": "premières", "dernier": "dernier", "derniere": "dernière",
    "derniers": "derniers", "dernieres": "dernières", "maniere": "manière",
    "manieres": "manières", "lumiere": "lumière", "lumieres": "lumières",
    "matiere": "matière", "matieres": "matières", "pays": "pays",
    "père": "père", "mere": "mère", "peres": "pères", "meres": "mères",
    "frere": "frère", "freres": "frères", "soeur": "sœur", "soeurs": "sœurs",
    "coeur": "cœur", "coeurs": "cœurs", "oeuvre": "œuvre", "oeuvres": "œuvres",
    "tresor": "trésor", "tresors": "trésors", "memoire": "mémoire",
    "memoires": "mémoires", "liberté": "liberté", "liberte": "liberté",
    "egalite": "égalité", "fraternite": "fraternité", "reussite": "réussite",
    "reussir": "réussir", "reussi": "réussi", "reflechir": "réfléchir",
    "reflexion": "réflexion", "reponse": "réponse", "reponses": "réponses",
    "rever": "rêver", "reve": "rêve", "reves": "rêves", "realite": "réalité",
    "realiser": "réaliser", "reste": "reste", "temoignage": "témoignage",
    "temoignages": "témoignages", "verite": "vérité", "verites": "vérités",
    "securite": "sécurité", "societe": "société", "societes": "sociétés",
    "universite": "université", "activite": "activité", "actualite": "actualité",
    "publicite": "publicité", "difficulte": "difficulté", "possibilite": "possibilité",
    "necessaire": "nécessaire", "generale": "générale", "general": "général",
    "generaux": "généraux", "nationale": "nationale", "francophonie": "francophonie",
    "cafe": "café", "cafes": "cafés", "theatre": "théâtre", "cinema": "cinéma",
    "poesie": "poésie", "poeme": "poème", "poemes": "poèmes", "musee": "musée",
    "musees": "musées", "systeme": "système", "systemes": "systèmes",
    "probleme": "problème", "problemes": "problèmes", "theme": "thème",
    "themes": "thèmes", "modele": "modèle", "modeles": "modèles",
    "numero": "numéro", "numeros": "numéros", "epoque": "époque", "epoques": "époques",
    "evenement": "événement", "evenements": "événements", "experience": "expérience",
    "different": "différent", "differente": "différente", "differents": "différents",
    "differences": "différences", "prefere": "préfère", "decision": "décision",
    "decisions": "décisions", "direction": "direction", "creation": "création",
    "situation": "situation", "generation": "génération", "education": "éducation",
    "information": "information", "informations": "informations",
    "presentation": "présentation", "conference": "conférence",
    "apparence": "apparence", "difference": "différence", "reference": "référence",
    "adresse": "adresse", "progres": "progrès", "acces": "accès", "succes": "succès",
    "interet": "intérêt", "resume": "résumé", "resumes": "résumés",
    "edition": "édition", "editions": "éditions", "editeur": "éditeur",
    "editeurs": "éditeurs", "auteur": "auteur", "auteurs": "auteurs",
}

ELISION_RE = re.compile(r"\b([LDSJCMNTldsjcmnt])\s+(?=[AEIOUYHÉÈÊÀÂÎÔÛÇaeiouyhéèêàâîôûç])")
STANDALONE_A_RE = re.compile(
    r"\bA\b(?=\s+(?:MA|MON|MES|TON|TA|TES|SON|SA|SES|LE|LA|LES|L'|UN|UNE|DES|DU|AU|AUX|"
    r"CE|CET|CETTE|CES|QUI|QUOI|QUE|PAS|PLUS|MOINS|TRAVERS|PARTIR|PROPOS|FAIT|BIEN|"
    r"NOUVEAU|PEINE|CÔTÉ|COTE|TRAVERS|TOUT|TOUS)\b)"
)
CAMERA_CONFUSIONS = {"0": "O", "1": "I", "5": "S", "8": "B", "|": "", "_": "", "~": ""}


# ---------------------------------------------------------------------------
# Stage 1: region of interest (cover quadrilateral)
# ---------------------------------------------------------------------------


def load_image(image_path: str) -> np.ndarray:
    image = cv2.imread(str(image_path), cv2.IMREAD_COLOR)
    if image is None:
        raise FileNotFoundError(f"Could not read image: {image_path}")
    return image


def order_quad(points: np.ndarray) -> np.ndarray:
    """Orders four points as top-left, top-right, bottom-right, bottom-left."""
    pts = np.asarray(points, dtype=np.float32).reshape(4, 2)
    s = pts.sum(axis=1)
    d = np.diff(pts, axis=1).ravel()
    # Sum/diff extremes can repeat on diamond-like quads; deduplicate indices.
    idx = [int(np.argmin(s)), int(np.argmin(d)), int(np.argmax(s)), int(np.argmax(d))]
    if len(set(idx)) < 4:
        # Fall back to clockwise sort around the centroid.
        centre = pts.mean(axis=0)
        angles = np.arctan2(pts[:, 1] - centre[1], pts[:, 0] - centre[0])
        pts = pts[np.argsort(angles)]
        s = pts.sum(axis=1)
        idx = [int(np.argmin(s)), int(np.argmin(np.diff(pts, axis=1).ravel())),
               int(np.argmax(s)), int(np.argmax(np.diff(pts, axis=1).ravel()))]
    ordered = pts[idx]
    # Ensure counter-clockwise / consistent orientation for the transform.
    if cv2.contourArea(ordered.astype(np.float32)) < 0:
        ordered = ordered[[0, 3, 2, 1]]
    return ordered.astype(np.float32)


def quad_score(quad: np.ndarray, width: int, height: int) -> float:
    """Scores a candidate cover quadrilateral; 0 or less means reject."""
    if quad is None or len(quad) != 4:
        return 0.0
    x, y, bw, bh = cv2.boundingRect(quad.astype(np.float32))
    if bw <= 0 or bh <= 0:
        return 0.0
    area = cv2.contourArea(quad.astype(np.float32))
    area_fraction = area / float(width * height)
    aspect = bw / float(bh)
    rectangularity = area / float(bw * bh)
    if not (ROI_MIN_AREA_FRACTION <= area_fraction <= ROI_MAX_AREA_FRACTION):
        return 0.0
    if not (ROI_ASPECT_RANGE[0] <= aspect <= ROI_ASPECT_RANGE[1]):
        return 0.0
    if rectangularity < ROI_MIN_RECTANGULARITY:
        return 0.0
    # Prefer large, well-filled, centred covers.
    cx = (x + bw / 2.0) / width
    cy = (y + bh / 2.0) / height
    centre_bonus = 1.0 - 0.6 * (abs(cx - 0.5) + abs(cy - 0.5))
    return area_fraction * rectangularity * max(0.1, centre_bonus)


def contour_quad_fallback(small: np.ndarray) -> Optional[Tuple[np.ndarray, str]]:
    """Edge/contour heuristic used when GrabCut cannot isolate the cover."""
    h, w = small.shape[:2]
    gray = cv2.cvtColor(small, cv2.COLOR_BGR2GRAY)
    blur = cv2.bilateralFilter(gray, 9, 75, 75)
    best: Optional[np.ndarray] = None
    best_score = 0.0
    for lo, hi in ((30, 90), (50, 150), (75, 200)):
        edges = cv2.Canny(blur, lo, hi)
        for k in (5, 7, 11):
            closed = cv2.morphologyEx(edges, cv2.MORPH_CLOSE, np.ones((k, k), np.uint8))
            closed = cv2.dilate(closed, np.ones((3, 3), np.uint8), iterations=1)
            contours, _ = cv2.findContours(closed, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)
            for contour in sorted(contours, key=cv2.contourArea, reverse=True)[:8]:
                if cv2.contourArea(contour) < w * h * ROI_MIN_AREA_FRACTION:
                    continue
                hull = cv2.convexHull(contour)
                peri = cv2.arcLength(hull, True)
                approx = cv2.approxPolyDP(hull, 0.025 * peri, True)
                if len(approx) == 4:
                    quad = approx.reshape(4, 2).astype(np.float32)
                    score = quad_score(quad, w, h)
                    if score > best_score:
                        best_score, best = score, quad
                    continue
                # Fall back to the minimum-area rectangle of the contour.
                rect = cv2.minAreaRect(hull)
                quad = cv2.boxPoints(rect).astype(np.float32)
                score = quad_score(quad, w, h) * 0.85
                if score > best_score:
                    best_score, best = score, quad
    if best is not None and best_score > 0:
        return order_quad(best), "contour"
    return None


def detect_cover_quad(image: np.ndarray) -> Tuple[Optional[np.ndarray], str]:
    """Returns (ordered quad in original pixel coordinates, source).

    Primary detector: GrabCut seeded with the central region treats the bright
    paper cover (including a red band) as foreground and the hand, dark couch
    and background clutter as background. The largest component's convex hull
    is approximated to a quadrilateral. If that fails, an edge/contour
    heuristic is tried. `source == "full"` means no usable quad was found and
    the caller should use the full image.
    """
    # GrabCut initialises its colour mixture with k-means; seeding OpenCV's
    # RNG makes the detected quadrilateral identical on every run and every
    # photo in a batch (results must not depend on earlier images).
    cv2.setRNGSeed(42)
    h, w = image.shape[:2]
    scale = ROI_MAX_SIDE / float(max(h, w))
    if scale < 1.0:
        small = cv2.resize(image, None, fx=scale, fy=scale, interpolation=cv2.INTER_AREA)
    else:
        small = image.copy()
        scale = 1.0
    sh, sw = small.shape[:2]

    rx, ry, rw, rh = ROI_RECT
    rect = (int(sw * rx), int(sh * ry), int(sw * rw), int(sh * rh))
    mask = np.zeros((sh, sw), np.uint8)
    bgd = np.zeros((1, 65), np.float64)
    fgd = np.zeros((1, 65), np.float64)
    try:
        cv2.grabCut(small, mask, rect, bgd, fgd, 5, cv2.GC_INIT_WITH_RECT)
        fg = np.where((mask == cv2.GC_FGD) | (mask == cv2.GC_PR_FGD), 255, 0).astype(np.uint8)
        fg = cv2.morphologyEx(fg, cv2.MORPH_CLOSE, np.ones((15, 15), np.uint8))
        fg = cv2.morphologyEx(fg, cv2.MORPH_OPEN, np.ones((9, 9), np.uint8))
        contours, _ = cv2.findContours(fg, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)
        if contours:
            contour = max(contours, key=cv2.contourArea)
            hull = cv2.convexHull(contour)
            peri = cv2.arcLength(hull, True)
            for eps in (0.02, 0.03, 0.05):
                approx = cv2.approxPolyDP(hull, eps * peri, True)
                if len(approx) == 4:
                    quad = approx.reshape(4, 2).astype(np.float32)
                    if quad_score(quad, sw, sh) > 0:
                        return order_quad(quad / scale), "grabcut"
                    break
            rect_quad = cv2.boxPoints(cv2.minAreaRect(hull)).astype(np.float32)
            if quad_score(rect_quad, sw, sh) > 0:
                return order_quad(rect_quad / scale), "grabcut"
    except cv2.error:
        pass

    fallback = contour_quad_fallback(small)
    if fallback is not None:
        quad, _ = fallback
        return order_quad(quad / scale), "contour"
    return None, "full"


# ---------------------------------------------------------------------------
# Stage 2: perspective correction
# ---------------------------------------------------------------------------


def pad_quad(quad: np.ndarray, fraction: float, width: int, height: int) -> np.ndarray:
    centre = quad.mean(axis=0)
    grown = centre + (quad - centre) * (1.0 + 2.0 * fraction)
    grown[:, 0] = np.clip(grown[:, 0], 0, width - 1)
    grown[:, 1] = np.clip(grown[:, 1], 0, height - 1)
    return grown.astype(np.float32)


def warp_cover(image: np.ndarray, quad: Optional[np.ndarray]) -> np.ndarray:
    """Warps the cover quad to a flat front-on rectangle (or returns image)."""
    if quad is None:
        return image
    h, w = image.shape[:2]
    padded = pad_quad(quad, ROI_PADDING, w, h)
    tl, tr, br, bl = padded
    out_w = int(round(max(np.linalg.norm(br - bl), np.linalg.norm(tr - tl))))
    out_h = int(round(max(np.linalg.norm(tr - br), np.linalg.norm(tl - bl))))
    if out_w < 60 or out_h < 60:
        return image
    dst = np.array([[0, 0], [out_w - 1, 0], [out_w - 1, out_h - 1], [0, out_h - 1]], np.float32)
    matrix = cv2.getPerspectiveTransform(padded, dst)
    # Cubic interpolation preserves the sharp edges of serif strokes.
    return cv2.warpPerspective(image, matrix, (out_w, out_h), flags=cv2.INTER_CUBIC,
                               borderMode=cv2.BORDER_REPLICATE)


# ---------------------------------------------------------------------------
# Stage 3 + 4: colour handling, denoising, upscaling, binarisation
# ---------------------------------------------------------------------------


def prepare_working_image(warped: np.ndarray) -> np.ndarray:
    """Scales the warped cover to a comfortable OCR resolution."""
    h, w = warped.shape[:2]
    longest = max(h, w)
    scale = OCR_TARGET_SIDE / float(longest)
    scale = min(scale, OCR_MAX_UPSCALE)
    if abs(scale - 1.0) < 0.02:
        return warped.copy()
    interp = cv2.INTER_CUBIC if scale > 1.0 else cv2.INTER_AREA
    return cv2.resize(warped, None, fx=scale, fy=scale, interpolation=interp)


def auto_contrast(gray: np.ndarray, low_pct: float = 2.0, high_pct: float = 98.0) -> np.ndarray:
    lo, hi = np.percentile(gray, [low_pct, high_pct])
    if hi <= lo:
        return gray.copy()
    norm = np.clip((gray.astype(np.float32) - lo) / (hi - lo) * 255.0, 0, 255)
    return norm.astype(np.uint8)


def build_variants(working: np.ndarray) -> Dict[str, np.ndarray]:
    """Builds the colour, colour-mask and thresholded images for OCR.

    Red text on white is the hard case for plain grayscale: red (high R, low
    G/B) is only mid-gray in luminance, so strokes blur into the paper.
    * `saturation_mask`: HSV saturation inverted (255 - S) makes saturated red
      strokes dark and white paper light, independent of overall brightness.
    * `red_mask`: R - (G+B)/2 highlights red ink and makes it dark on light;
      averaged with the inverted saturation mask it keeps both dark red
      title strokes and white lettering on the red band readable.
    * `gray_otsu` and `gray_adaptive` provide the requested binarisation
      alternatives (denoised grayscale, auto-contrasted; Otsu for global
      contrast and Gaussian adaptive threshold for uneven lighting).
    """
    gray = cv2.cvtColor(working, cv2.COLOR_BGR2GRAY)
    denoised = cv2.fastNlMeansDenoising(gray, None, h=7, templateWindowSize=7, searchWindowSize=21)
    denoised = auto_contrast(denoised)

    hsv = cv2.cvtColor(working, cv2.COLOR_BGR2HSV)
    # No blur on the colour masks: display type has thick strokes, and blurring
    # shaved the counter of letters such as R (RACONTÉ -> ACONTÉ).
    saturation_mask = 255 - hsv[:, :, 1]

    b, g, r = cv2.split(working.astype(np.int16))
    redness = np.clip(r - (g + b) // 2, 0, 255).astype(np.uint8)
    # Text is red (high redness) -> invert so it becomes dark on light paper.
    inverse_red = 255 - redness
    # Combining the redness mask with the inverted saturation mask made the
    # OCR markedly more stable on red display type: one mask is weak on pale
    # serifs (small redness) and the other on dark red lettering. Both are
    # "red ink dark, paper light", so averaging keeps the polarity coherent
    # and Tesseract reads the full title without dropping the leading R.
    red_mask = cv2.addWeighted(inverse_red, 0.5, saturation_mask, 0.5, 0)

    blurred_gray = cv2.GaussianBlur(denoised, (3, 3), 0)
    _, otsu = cv2.threshold(blurred_gray, 0, 255, cv2.THRESH_BINARY + cv2.THRESH_OTSU)
    adaptive = cv2.adaptiveThreshold(
        blurred_gray, 255, cv2.ADAPTIVE_THRESH_GAUSSIAN_C, cv2.THRESH_BINARY,
        blockSize=101,  # about one display-type cap height on a 2200 px cover
        C=12,          # mild bias: keeps faint antialiased edges, avoids salt noise
    )

    return {
        "color": working.copy(),
        "saturation_mask": saturation_mask,
        "red_mask": red_mask,
        "gray_otsu": otsu,
        "gray_adaptive": adaptive,
        "_gray_clean": denoised,
    }


# ---------------------------------------------------------------------------
# Stage 5: Tesseract OCR with PSM 6 and 11 -> structured lines
# ---------------------------------------------------------------------------


def tesseract_languages(tessdata_dir: Optional[str]) -> List[str]:
    """Lists installed Tesseract languages for diagnostics."""
    cmd = ["tesseract", "--list-langs"]
    env = os.environ.copy()
    if tessdata_dir:
        env["TESSDATA_PREFIX"] = tessdata_dir
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, env=env, timeout=20)
    except (OSError, subprocess.SubprocessError):
        return []
    return [line.strip() for line in (out.stdout + "\n" + out.stderr).splitlines()
            if line.strip() and not line.lower().startswith("list of")]


def parse_tsv(tsv: str, x_scale: float = 1.0, y_scale: float = 1.0) -> List[dict]:
    """Groups Tesseract TSV word rows (level 5) into lines with bboxes."""
    lines: Dict[Tuple[int, int, int], dict] = {}
    for row in tsv.splitlines()[1:]:
        cols = row.split("\t")
        if len(cols) < 12:
            continue
        try:
            level, _page, block, par, line, _word = (int(cols[i]) for i in range(6))
            left, top, width, height = (float(cols[i]) for i in range(6, 10))
            conf = float(cols[10])
        except ValueError:
            continue
        text = cols[11].strip()
        if level != 5 or not text:
            continue
        key = (block, par, line)
        entry = lines.setdefault(key, {"words": [], "confs": [], "bbox": [1e9, 1e9, 0.0, 0.0]})
        entry["words"].append(text)
        entry["confs"].append(conf)
        x0, y0 = left * x_scale, top * y_scale
        x1, y1 = (left + width) * x_scale, (top + height) * y_scale
        entry["bbox"][0] = min(entry["bbox"][0], x0)
        entry["bbox"][1] = min(entry["bbox"][1], y0)
        entry["bbox"][2] = max(entry["bbox"][2], x1)
        entry["bbox"][3] = max(entry["bbox"][3], y1)
    result = []
    for key in sorted(lines.keys()):
        entry = lines[key]
        result.append({
            "text": " ".join(entry["words"]),
            "confidence": round(float(np.mean(entry["confs"])), 1),
            "bbox": [int(round(v)) for v in entry["bbox"]],
        })
    return result


def run_tesseract(
    image: np.ndarray,
    psm: int,
    lang: str = "fra",
    tessdata_dir: Optional[str] = None,
    timeout: int = 60,
) -> List[dict]:
    """Runs Tesseract TSV output on a numpy image and returns line records."""
    if image is None or image.size == 0:
        return []
    fd, tmp_path = tempfile.mkstemp(prefix="cover_ocr_", suffix=".png")
    os.close(fd)
    try:
        cv2.imwrite(tmp_path, image)
        cmd = [
            "tesseract", tmp_path, "stdout",
            "-l", lang,
            "--psm", str(psm),
            "--oem", "1",  # LSTM only; required for tessdata_best/tessdata_fast
            "-c", "tessedit_create_tsv=1",
            # Keep single spaces between words in TSV output for clean joining.
            "-c", "preserve_interword_spaces=0",
        ]
        if tessdata_dir:
            cmd += ["--tessdata-dir", tessdata_dir]
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        if proc.returncode != 0:
            raise RuntimeError(f"tesseract failed ({proc.returncode}): {proc.stderr.strip()[:300]}")
        return parse_tsv(proc.stdout)
    finally:
        try:
            os.unlink(tmp_path)
        except OSError:
            pass


# ---------------------------------------------------------------------------
# Stage 6: post-processing (NFC, conservative French fixes, junk filtering)
# ---------------------------------------------------------------------------


def _apply_case(original: str, replacement: str) -> str:
    letters = [c for c in original if c.isalpha()]
    if letters and all(c.isupper() for c in letters) and len(letters) > 1:
        return replacement.upper()
    if original[:1].isupper():
        return replacement[:1].upper() + replacement[1:]
    return replacement


def _fix_token(token: str, extra_lexicon: Dict[str, str]) -> str:
    """Fixes a single word only when the correction is unambiguous."""
    # Common OCR digit/symbol confusions inside all-caps words ("RAC0NTÉ").
    if any(ch.isdigit() or ch in "|_~" for ch in token):
        letters = sum(ch.isalpha() for ch in token)
        if letters >= 2:
            fixed = "".join(CAMERA_CONFUSIONS.get(ch, ch) for ch in token)
            if len(fixed) >= 2 and all(c.isalpha() or c in "ÉÈÊÀÂÎÔÛÇ'-" for c in fixed):
                token = fixed
    lower = token.lower()
    if any(ch in lower for ch in "éèêëàâäîïôöùûüçœ"):
        return token
    if lower in extra_lexicon and lower not in COMMON_UNACCENTED:
        return _apply_case(token, extra_lexicon[lower])
    if lower in ACCENT_FIXES and lower not in COMMON_UNACCENTED:
        return _apply_case(token, ACCENT_FIXES[lower])
    return token


def load_lexicon(path: Optional[str]) -> Dict[str, str]:
    """Loads an optional `<unaccented>\\t<accented>` lexicon file."""
    lexicon: Dict[str, str] = {}
    if not path:
        return lexicon
    p = Path(path)
    if not p.is_file():
        return lexicon
    for line in p.read_text(encoding="utf-8").splitlines():
        parts = line.split("\t")
        if len(parts) >= 2 and parts[0].strip() and parts[1].strip():
            lexicon[parts[0].strip().lower()] = parts[1].strip()
    return lexicon


def is_meaningful_line(line: dict) -> bool:
    text = line.get("text", "").strip()
    if not text:
        return False
    letters = sum(ch.isalpha() for ch in text)
    if letters < MIN_LINE_LETTERS:
        return False
    ratio = letters / max(1, len(text))
    return line.get("confidence", 0.0) >= MIN_LINE_CONFIDENCE and ratio >= MIN_LETTER_RATIO


def postprocess_lines(lines: Sequence[dict], lexicon: Dict[str, str]) -> List[dict]:
    """Normalises Unicode, strips OCR junk and applies conservative French fixes."""
    cleaned: List[dict] = []
    for line in lines:
        text = unicodedata.normalize("NFC", line.get("text", ""))
        # Normalise spaces and strip stray OCR edge symbols ("|", "_", "~", "—").
        text = re.sub(r"\s+", " ", text).strip()
        text = re.sub(r"^[\s|_~*•·:;.,]+|[\s|_~*]+$", "", text)
        # Join words that Tesseract split with an elision ("L ESCLAVAGE").
        text = ELISION_RE.sub(lambda m: m.group(1) + "'", text)
        # "A MA FILLE" -> "À MA FILLE" only in the confirmed grammatical context.
        text = STANDALONE_A_RE.sub("À", text)
        words = [_fix_token(w, lexicon) for w in text.split(" ")]
        text = " ".join(w for w in words if w)
        if not text:
            continue
        cleaned.append({
            "text": text,
            "confidence": round(float(line.get("confidence", 0.0)), 1),
            "bbox": [int(v) for v in line.get("bbox", [0, 0, 0, 0])],
        })
    return cleaned


def line_quality_score(text: str) -> float:
    """Heuristic plausibility of a line (used only for candidate selection)."""
    if not text:
        return 0.0
    letters = sum(ch.isalpha() for ch in text)
    ratio = letters / max(1, len(text))
    tokens = text.split()
    if not tokens:
        return 0.0
    tiny = sum(1 for t in tokens if sum(c.isalpha() for c in t) <= 1) / len(tokens)
    return ratio * (1.0 - 0.5 * tiny)


def score_candidate(lines: Sequence[dict]) -> Tuple[float, float]:
    """Scores an OCR result: confidence, clean lines, junk penalty and coverage.

    The variant with the highest score wins; confidence alone would favour a
    short, clean result over one that also reads the subtitle, while coverage
    alone would reward noisy symbol soup.
    """
    if not lines:
        return 0.0, 0.0
    good = [l for l in lines if is_meaningful_line(l) and line_quality_score(l["text"]) >= 0.68]
    junk = [l for l in lines if l not in good]
    if not good:
        return 0.0, 0.0
    mean_conf = float(np.mean([l["confidence"] for l in good]))
    weighted = sum(l["confidence"] * line_quality_score(l["text"]) for l in good) / len(good)
    letters = sum(sum(c.isalpha() for c in l["text"]) for l in good)
    # Completeness matters: a short clean fragment must not beat a result that
    # also reads the subtitle. Each recognised letter adds a small, capped bonus.
    coverage = min(45.0, letters * 0.45)
    score = 0.68 * weighted + 0.32 * mean_conf + coverage - 9.0 * len(junk)
    return float(score), float(np.mean([l["confidence"] for l in lines]))


# ---------------------------------------------------------------------------
# Debug output
# ---------------------------------------------------------------------------


def save_debug_outputs(
    debug_dir: str,
    original: np.ndarray,
    working: np.ndarray,
    quad: Optional[np.ndarray],
    roi_source: str,
    variants: Dict[str, np.ndarray],
    result: dict,
) -> None:
    out = Path(debug_dir)
    out.mkdir(parents=True, exist_ok=True)
    # 01: ROI overlay on a readable, downscaled copy of the original photo.
    overlay = original.copy()
    if quad is not None:
        cv2.polylines(overlay, [quad.astype(np.int32)], True, (0, 255, 0), max(3, overlay.shape[1] // 300))
        for i, (px, py) in enumerate(quad.astype(int)):
            cv2.circle(overlay, (int(px), int(py)), max(8, overlay.shape[1] // 80), (0, 255, 255), -1)
            cv2.putText(overlay, "TL TR BR BL".split()[i], (int(px) + 10, int(py) + 30),
                        cv2.FONT_HERSHEY_SIMPLEX, 0.9, (0, 255, 255), 2, cv2.LINE_AA)
    scale = 1200 / float(max(overlay.shape[:2]))
    if scale < 1.0:
        overlay = cv2.resize(overlay, None, fx=scale, fy=scale, interpolation=cv2.INTER_AREA)
    cv2.imwrite(str(out / "01_roi_quad.png"), overlay)
    # 02: flat, front-on crop after perspective correction.
    cv2.imwrite(str(out / "02_warped_cover.png"), working)
    # 03: denoised auto-contrast grayscale before thresholding.
    cv2.imwrite(str(out / "03_gray_clean.png"), variants["_gray_clean"])
    # 04: saturation mask (red ink becomes dark on white paper).
    cv2.imwrite(str(out / "04_mask_saturation.png"), variants["saturation_mask"])
    # 05: redness mask (red channel minus green/blue).
    cv2.imwrite(str(out / "05_mask_redness.png"), variants["red_mask"])
    # 06/07: the two binarisation strategies.
    cv2.imwrite(str(out / "06_threshold_otsu.png"), variants["gray_otsu"])
    cv2.imwrite(str(out / "07_threshold_adaptive.png"), variants["gray_adaptive"])
    # 08/09: final images that were fed to Tesseract for the best variant/PSM.
    for name in ("color", "saturation_mask", "red_mask", "gray_otsu", "gray_adaptive"):
        if name == result.get("variant"):
            cv2.imwrite(str(out / "08_winner_input.png"), variants[name])
    (out / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    (out / "result.txt").write_text(result.get("text", "") + "\n", encoding="utf-8")
    (out / "info.txt").write_text(
        f"roi_source: {roi_source}\nvariant: {result.get('variant')}\npsm: {result.get('psm')}\n",
        encoding="utf-8",
    )


# ---------------------------------------------------------------------------
# Public entry point
# ---------------------------------------------------------------------------


def extract_cover_text(
    image_path: str,
    *,
    lang: str = "fra",
    tessdata_dir: Optional[str] = None,
    debug_dir: Optional[str] = None,
    psm_modes: Sequence[int] = OCR_PSMS,
    lexicon_path: Optional[str] = None,
) -> dict:
    """Extracts cover text using the full multi-stage pipeline.

    Parameters
    ----------
    image_path : path to the smartphone photo of the book cover.
    lang : Tesseract language(s); default "fra". Use "fra+eng" if English
        blurbs/author names must be read with the English model too.
    tessdata_dir : directory holding the accent-aware `fra.traineddata`
        (tessdata_best is recommended). If None, Tesseract's default lookup
        (TESSDATA_PREFIX or its built-in tessdata directory) is used.
    debug_dir : when given, intermediate images and result.txt/json are saved.
    psm_modes : page segmentation modes to compare; defaults to 6 and 11.
    lexicon_path : optional TSV file of `<unaccented>\\t<accented>` words used
        for conservative accent restoration (never overrides valid unaccented
        words listed in COMMON_UNACCENTED).
    """
    original = load_image(image_path)
    height, width = original.shape[:2]
    quad, roi_source = detect_cover_quad(original)
    warped = warp_cover(original, quad) if quad is not None else original
    working = prepare_working_image(warped)
    variants = build_variants(working)
    lexicon = load_lexicon(lexicon_path)

    candidates: List[dict] = []
    best: Optional[dict] = None
    for variant_name in ("color", "saturation_mask", "red_mask", "gray_otsu", "gray_adaptive"):
        variant_image = variants[variant_name]
        for psm in psm_modes:
            raw_lines = run_tesseract(variant_image, psm, lang=lang, tessdata_dir=tessdata_dir)
            processed = postprocess_lines(raw_lines, lexicon)
            score, mean_conf = score_candidate(processed)
            candidate = {
                "variant": variant_name,
                "psm": int(psm),
                "score": round(score, 2),
                "mean_confidence": round(mean_conf, 1),
                "lines": processed,
                "text": "\n".join(l["text"] for l in processed),
            }
            candidates.append(candidate)
            if best is None or score > best["score"]:
                best = candidate

    # Always keep a winner even if every line was filtered (empty text result).
    if best is None:
        best = {"variant": "color", "psm": int(psm_modes[0]), "score": 0.0,
                "mean_confidence": 0.0, "lines": [], "text": ""}

    # Only clean, readable lines make it into the returned lines/text; symbol
    # soup is kept in the candidates list for debugging.
    output_lines = [l for l in best["lines"] if is_meaningful_line(l) and line_quality_score(l["text"]) >= 0.6]
    if best["lines"] and not output_lines:
        output_lines = best["lines"]
    output_text = "\n".join(l["text"] for l in output_lines)

    result = {
        "image": str(image_path),
        "image_size": [width, height],
        "roi": {
            "found": quad is not None,
            "source": roi_source,
            "corners": [[round(float(x), 1), round(float(y), 1)] for x, y in quad] if quad is not None else None,
        },
        "variant": best["variant"],
        "psm": best["psm"],
        "text": output_text,
        "lines": output_lines,
        "mean_confidence": round(float(np.mean([l["confidence"] for l in output_lines])), 1) if output_lines else 0.0,
        "score": best["score"],
        "languages": {"requested": lang, "installed": tesseract_languages(tessdata_dir)},
        "candidates": [
            {k: c[k] for k in ("variant", "psm", "score", "mean_confidence", "text")}
            for c in candidates
        ],
    }

    if debug_dir:
        save_debug_outputs(debug_dir, original, working, quad, roi_source, variants, result)
    return result


def _main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Extract text from a photographed book cover.")
    parser.add_argument("image", help="path to the cover photo")
    parser.add_argument("--debug-dir", default=None, help="folder for intermediate images")
    parser.add_argument("--lang", default="fra", help="Tesseract language(s), default fra")
    parser.add_argument("--tessdata-dir", default=os.environ.get("COVER_OCR_TESSDATA"),
                        help="folder containing accent-aware traineddata (e.g. tessdata_best)")
    parser.add_argument("--lexicon", default=None, help="optional unaccented<TAB>accented lexicon")
    parser.add_argument("--json", action="store_true", help="print the full JSON result")
    args = parser.parse_args(argv)
    result = extract_cover_text(
        args.image, lang=args.lang, tessdata_dir=args.tessdata_dir,
        debug_dir=args.debug_dir, lexicon_path=args.lexicon,
    )
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(f"ROI: {result['roi']['source']}  variant: {result['variant']}  psm: {result['psm']}  "
              f"confidence: {result['mean_confidence']}")
        print(result["text"])
    return 0


if __name__ == "__main__":
    sys.exit(_main())
