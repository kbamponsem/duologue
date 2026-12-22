# Duologue UI Design Contract (v2)

This file is the single source of truth for the Duologue interface. Any UI change must respect it.
`pnpm check:design` parses the token blocks below and compares them with `:root` in `src/style.css`,
then checks the structure rules in sections 3 and 8.

Related files:

- `src/style.css` holds the only stylesheet. Tokens live in `:root` and in `[data-theme]` overrides.
- `src/App.vue` is the app shell: top bar, Library and Reader destinations, and the sheet host.
- `src/components/*.vue` holds one component per screen region or sheet.
- `scripts/check-design.mjs` guards this document.

---

## 1. Concept

Duologue is a reading room with a shelf at the door. The Library is the shelf. The Reader is the room.
Setup (languages, engines, models) lives behind the door in a sheet that you open once and then forget.

The identity comes from one fact about the product: every page holds two languages at once. The
interface makes that visible in a single, deliberate way. Each translated paragraph sits under its
original, set in a second ink, indented by the width of a printer's em. Nothing else in the app is
drawn that way, so the device becomes recognisable at a glance.

### Design plan

- **Subject:** translating whole books for private reading, on a phone in bed or a laptop at a desk.
- **Audience:** readers who know one of the two languages well and want the other one close by.
- **Primary job:** read the book. Everything else is secondary and should get out of the way.
- **Hero:** the bilingual paragraph in the Reader. The indent, the second ink and the running head
  together carry the identity.
- **Palette:** six named values. Slate-stone shell, paper reader, ink text, verdigris accent,
  ochre translation ink, and a warm rust for review flags.
- **Type:** four bundled families with distinct jobs. BBH Bartle (caps) is the display face for
  the wordmark, screen titles, chapter titles and sheet titles. Bowlby One sets buttons and
  section headings. Hanken Grotesk is the everyday interface face. Newsreader is the reading face
  for book prose and book titles in lists.
- **Layout:** left-aligned UI, justified reader prose with hyphenation, a single centred column in
  the Reader at 62 to 68 characters per line.
- **Structure rule:** rules, borders and numerals appear only where they encode something real (a
  chapter boundary, a review flag, a sequence in setup). They never decorate.

### Review against the brief

The first draft of this plan leaned on the default kit: a cream background with a terracotta accent,
a single serif accent word in the headline, a grid of identical rounded cards, eyebrow labels above
every section, and middle-dot meta strings. Each of those is a generic choice that would fit any
reading app. The revised plan drops them. The shell is cool rather than cream. The accent is a
verdigris green that matches printed bilingual editions, not the usual interface blue or orange.
Cards become rules and tonal fills. Meta lines use plain separators such as a comma or a line break.
The bilingual paragraph replaces the card as the main visual idea.

---

## 2. Design tokens (enforced)

The first block is the light theme. `pnpm check:design` compares it with `:root` in `src/style.css`.

```json tokens
{
  "shell": "#e7eae8",
  "shell-raised": "#eff2f0",
  "surface": "#f7f8f6",
  "fill": "#dde2df",
  "fill-strong": "#cfd6d1",
  "rule": "#c5cdc8",
  "text": "#18201d",
  "text-muted": "#5a6661",
  "text-faint": "#7d8984",
  "accent": "#1f6f5c",
  "accent-hover": "#185a4b",
  "accent-soft": "#d6e9e3",
  "paper": "#fcfbf7",
  "paper-text": "#23211d",
  "translation-ink": "#7a5a2e",
  "review": "#a4481f",
  "success": "#2e6b3f",
  "danger": "#a12c20",
  "radius-lg": "18px",
  "radius-md": "12px",
  "radius-sm": "8px",
  "appbar-h": "54px",
  "bottombar-h": "64px",
  "measure": "66ch"
}
```

The second block is the dark theme, applied with `[data-theme="dark"]` and by `prefers-color-scheme`
when the user has not chosen one. Keys match the first block exactly, so the check can compare them.

```json tokens-dark
{
  "shell": "#131a17",
  "shell-raised": "#1a231f",
  "surface": "#1d2622",
  "fill": "#26312c",
  "fill-strong": "#33403a",
  "rule": "#3a4640",
  "text": "#e6ebe8",
  "text-muted": "#a2aea8",
  "text-faint": "#7f8b85",
  "accent": "#5fb79c",
  "accent-hover": "#7ac7ad",
  "accent-soft": "#1f3a32",
  "paper": "#1a1f1c",
  "paper-text": "#dcd8cf",
  "translation-ink": "#d2a86b",
  "review": "#e08a5c",
  "success": "#7cc58f",
  "danger": "#ef8a7e",
  "radius-lg": "18px",
  "radius-md": "12px",
  "radius-sm": "8px",
  "appbar-h": "54px",
  "bottombar-h": "64px",
  "measure": "66ch"
}
```

### Reader themes

The reader has four looks. Each is a set of overrides for `paper`, `paper-text`, `translation-ink`
and `rule` only. The shell does not change when the reader theme changes.

| Theme | paper | paper-text | translation-ink | Notes |
|---|---|---|---|---|
| Paper (default) | #fcfbf7 | #23211d | #7a5a2e | Matches the light shell |
| Linen | #f4efe3 | #2b2722 | #6b4f22 | Warmer, for long sessions |
| Slate | #222a27 | #d7dcd8 | #c9a36a | Dark reading without a full dark shell |
| Ink | #101512 | #c9cfcb | #d0a26a | OLED-friendly, highest contrast |

Translation ink in every theme must reach WCAG AA (4.5:1) against its paper.

### Typography

- **BBH Bartle** (bundled, caps-only display face, weight 400): the wordmark (outlined in the
  logo files), screen titles (`Library`), chapter titles in the Reader, and sheet titles. Set in
  uppercase with +1% tracking.
- **Bowlby One** (bundled, weight 400): buttons and section headings inside sheets.
- **Hanken Grotesk** (variable, bundled): every other piece of interface text — labels, meta,
  counts, fields, tags, navigation, body copy.
- **Newsreader** (variable, bundled): book prose inside the Reader, book titles in lists and the
  Reader header. Optical size axis on; the `opsz` value follows the font size.
- **Stacks:** `--display: "BBH Bartle", "Hanken Grotesk", sans-serif;`
  `--bold: "Bowlby One", "Hanken Grotesk", sans-serif;`
  `--sans: "Hanken Grotesk", "Helvetica Neue", system-ui, sans-serif;`
  `--serif: "Newsreader", "Iowan Old Style", "Georgia", serif;`
  No monospace face. File paths on the About screen use `--sans` with `font-variant-numeric: tabular-nums`.

Type scale, UI:

| Role | Face | Size | Weight | Notes |
|---|---|---|---|---|
| Screen title | BBH Bartle | 28 px phone, 34 px desktop | 400 | Uppercase, +1% tracking |
| Chapter title | BBH Bartle | `clamp(22px, 2.6vw, 32px)` (`22px` phone) | 400 | Uppercase, +1% tracking |
| Sheet title | BBH Bartle | 19 px phone, 21 px desktop | 400 | Uppercase |
| Section title | Bowlby One | 13.5 px | 400 | Sits above a rule, not in a card |
| Button | Bowlby One | 12.5 px | 400 | Sentence case |
| Body | Hanken Grotesk | 15 px | 400 | Line height 1.5 |
| Meta | Hanken Grotesk | 13 px | 400 | Uses `--text-muted`, separated by line breaks or commas |

Type scale, reader (Newsreader):

| Role | Size | Weight | Notes |
|---|---|---|---|
| Book title in header | 17 px | 600 | Single line, truncated |
| Chapter title | `clamp(22px, 2.6vw, 32px)` | 400 | BBH Bartle caps, left-aligned, 1.15 line height |
| Prose | `clamp(18px, 1.2vw + 14px, 21px)` | 400 | Line height 1.65, justified with hyphens |
| Translation | 0.94 em of prose | 400 | Same family, `translation-ink`, indent 1 em, 0.4 em above |

Typographic rules:

- Labels are sentence case. Do not use all caps, letter-spaced eyebrows or small caps for labels.
- Never accent a single word in a heading.
- Numbers in lists use tabular figures.
- Ellipsis is the character `…`. Quotation marks are curly.

### Spacing, radii, elevation

- Spacing scale: 4, 8, 12, 16, 24, 32, 48, 72 px. Screen edge padding is 20 px on phones and 48 px
  on desktop. The reader column is centred and never full width.
- Radii: `--radius-lg` for sheets and the cover image frame, `--radius-md` for inputs and buttons,
  `--radius-sm` for chips. Covers use a fixed 3 px radius regardless of size.
- Elevation: only floating surfaces cast a shadow. The sheet and the translation status use
  `0 12px 32px rgba(0,0,0,.12)` in light and `0 12px 32px rgba(0,0,0,.5)` in dark. Cards, lists and
  buttons cast no shadow.
- Material: the top bar and the phone bottom bar use `--shell-raised` at 88% opacity with
  `backdrop-filter: blur(18px) saturate(1.4)`. Falls back to an opaque fill when blur is unsupported.

### Icons

24 px outline icons, 1.5 px stroke, round caps and joins, `currentColor`. One icon family for the
whole app. No emoji anywhere in the interface. Icons never stand alone for a destructive action.

---

## 3. Application shell

Two destinations: **Library** and **Reader**. Setup is a sheet, not a tab.

```
Phone (≤ 760 px)                         Desktop (> 760 px)
┌────────────────────────┐               ┌────────────────────────────────┐
│ Duologue          Setup ⚙│ 54px          │ Duologue       Library    Setup    │ 54px
├────────────────────────┤               ├────────────────────────────────┤
│                        │               │  Shelf (library screen content)│
│  screen content        │               │                                │
│                        │               │                                │
├────────────────────────┤ 64px          └────────────────────────────────┘
│  Library   Reading     │
└────────────────────────┘
```

- **Top bar (`header.topbar`):** sticky, `--shell-raised` material. Left: the wordmark "Duologue"
  in Newsreader. Centre on desktop: the two destination links. Right: the translation status
  (when a job runs) and the Setup button. The Setup button is a labelled text button on desktop
  and an icon with the label "Setup" below it on phones.
- **Destinations:** "Library" and "Reading". "Reading" is enabled only when a book is open. Current
  destination carries `aria-current="page"`. On phones these sit in the bottom bar with a 44 px
  minimum touch height. On desktop they are text links in the top bar with a 2 px accent underline.
- **Reader mode:** on phones, the bottom bar and the top bar hide while reading (see section 5).
  On desktop the top bar stays and the reader column sits under it.
- **Deep links:** the hash holds the destination and book: `#library`, `#read/<bookId>`, and
  `#setup/<section>`. Restored on load and on `hashchange`.
- **Browser preview:** a one-line notice in the top bar, not a banner. It reads "Preview with sample
  books. Nothing is saved on this device."

---

## 4. Screens

### 4.1 Library

The Library is a shelf, not a card grid. Each book is a row with a spine-width cover on the left and
a text column on the right, separated from the next book by a 1 px `--rule` line. The list is the
primary layout on all sizes. On desktop, the list becomes two columns of rows.

- **Heading:** "Library", with a count on the same line in `--text-muted`: "6 books".
- **Continue reading:** the first row when a book is in progress. It is taller and shows a thin
  progress line under the title: "Chapter 4 of 22, 38 percent translated". Only one book can be
  continued at a time in the list; others sit below in last-opened order.
- **Row content:** cover (56 × 80 px), title (Newsreader 18 px), author on its own line in
  `--text-muted`, then one meta line: "French to English, 22 chapters". A translation progress
  line sits under it: a 3 px track in `--accent` with the text "412 of 980 paragraphs". Finished
  books replace the progress line with the word "Translated" in `--success`.
- **Covers:** taken from the EPUB when present. Otherwise a typeset cover: the title in Newsreader
  on `--fill` with a single 1 px `--rule` frame. No generated gradients.
- **Import:** a plain line at the top of the list, "Add a book", with a file button. On desktop,
  dropping a file anywhere in the window starts the import. The import sheet shows the file name,
  detected language, and two buttons: "Start translating" (primary) and "Save without translating"
  (ghost).
- **Empty state:** the shelf is empty. The text reads "No books yet. Add an EPUB, TXT or DOCX file
  to start." The button reads "Add a book". No illustration.
- **Search:** a single field above the list, shown when the library has more than six books. It
  filters on title and author. No command palette.

### 4.2 Reader

The Reader is one column of text on a paper surface. The paper is set apart from the shell by a
slightly warmer tone and no border.

**Reading mode (Google Play Books model):** the Reading destination is immersive. The shell bars
give way to the reader's own bars, which sit over the paper with a translucent theme background
and hide when the reader taps the middle of the page or scrolls down. The top bar holds the back
button (return to Library), the book title and chapter name, a "Pages" link for captured books
(opens the captured-pages sheet), the view control and the translation status button. The bottom bar holds Contents, a chapter scrubber with "Page X of Y" and percent or
chapter count, and the Aa button (reading settings). Desktop shows edge chevrons; phones turn a
page when the left or right edge is tapped. It does not hold actions for translating.

**Running head:** the reader prints the language pair once per chapter at the top of the column:
"French, translated into English". It is set in `--text-muted` and `--sans`, 13 px, under the
chapter title. It is the only place the language pair appears in the Reader.

**Chapter title:** left-aligned, Newsreader at the reader title size, followed by one 1 px `--rule`
line 24 px below it. If the first paragraph repeats the title, the title is shown once and the
paragraph is not duplicated.

**Paragraph pairs:** each original paragraph is followed by its translation in `--translation-ink`,
indented 1 em. No box, rail, icon or label sits beside either paragraph. A paragraph that has not
been translated shows only the original. Nothing marks it as missing.

**Flagged paragraphs:** a 1 px dotted underline under the original in `--review`, with one line of
text beneath: "Flagged for review. Tap to see why." The flag is never shown by colour alone.

**Actions per paragraph:** on pointer devices, hovering a paragraph shows a small "Translate" text
button at the right margin. On touch devices, long-pressing a paragraph opens a small menu with
"Translate", "Flag" and "Copy". Nothing else appears in the flow.

**Reading surface:** `--paper` background, 64 px side margin on desktop, 22 px on phones, max
column width `--measure`. Vertical rhythm: 1.1 em between paragraphs. Headings in the text take the
chapter title style one level smaller.

**Views:** a text control in the reader header, not a segmented switch:

- "Both" (default): original and translation together.
- "Original": source text only.
- "Translation": translated text only. If nothing is translated, the column shows one line: "No
  paragraphs translated yet in this chapter. Translate this chapter."

The choice is stored per book in `localStorage` under `lector:view:<bookId>`.

**Chapters:** opened from the contents button in a sheet listing every chapter in order. Each row
shows the chapter title and a small translation state: a filled dot for complete, a half dot for
partial, an empty dot for not started. The current chapter has a 2 px accent bar on its left edge.
There are no previous/next chapter buttons at the foot of the column: touch readers turn pages by
sliding left/right (and tapping the left/right edges), while desktop keeps subtle edge chevrons and
the chapter scrubber.

**Position:** the last viewed chapter and scroll position are stored per book in `localStorage`
under `lector:pos:<bookId>`. A thin 2 px accent line at the very top of the viewport shows progress
through the whole book, and the bottom scrubber moves between chapters. Reading settings use
theme circles, a text-size slider, line spacing, typeface and justification.

**Empty state (no book open):** the Reading destination shows the line "No book open. Choose one
from the library." and a single text button "Go to Library".

### 4.3 Translation progress

Translation runs as a job. Its status lives in the top bar, not in a floating pill, so it never
covers text.

- **Top bar status:** a 16 px ring in `--accent` filling as progress rises, with the text "Translating, 38 percent" on desktop and only the ring on phones. With no job the control reads "Translate" and opens the translation sheet.
- **Starting translation:** the translation sheet offers "Translate this page" (only the page/chapter you are reading) and "Translate whole book" (every untranslated paragraph). When a job is complete and new pages were added, the same page/book choices appear for the remaining paragraphs.
- **Status sheet:** tapping the status opens a bottom sheet with: the book title, the current chapter,
  the progress line "412 of 980 paragraphs", the estimated time remaining, a count of paragraphs
  reused from memory, a count of paragraphs flagged, and two buttons. "Pause" (secondary) and
  "Stop translating" (danger, with a confirm step).
- **Streaming:** paragraphs appear under their originals as each one finishes. The new translation
  fades in over 200 ms. This is the one motion that answers a change in the content rather than
  decorating the screen. Reduced motion shows the text without the fade.
- **States:** queued, running, paused, complete, failed. Failed shows the reason in plain words and
  one action: "Try again" or "Open settings".

### 4.4 Reading settings

Opened from the Aa button. A small sheet anchored to the button on desktop and a bottom sheet on
phones.

- Font size: a stepper with "A" small and "A" large, no numbers shown.
- Line spacing: Compact, Comfortable, Open.
- Typeface: Newsreader or Hanken Grotesk for prose.
- Theme: Paper, Linen, Slate, Ink. Each is a swatch with its name beneath.
- Justified text: a switch labelled "Justify text", on by default.

Settings apply live. Nothing has a Save button.

### 4.5 Setup

Setup is a sheet with four sections, reached from the Setup button. On desktop it opens as a
right-hand panel of 420 px. On phones it opens full height.

1. **Languages.** "Book language" and "Translate into" fields, with a swap control between them.
   Helper text: "Books are not translated into their own language."
2. **Translator.** A segmented choice: "Built in", "Local server", "Mock for testing". The fields
   under each choice appear only for that choice. Built in shows the active model name and a GPU
   layers field. Local server shows the URL and model name. Mock shows one line: "Returns sample
   text. Use it to check the layout."
3. **Model.** The model list. Each model is a row: name, size, a one-line speed estimate for this
   device, and a radio-style selection. Downloads show a row-level progress line with pause and
   cancel. Models are never selected automatically. "Get more models" is a text link that opens a
   sub-sheet for custom catalogue URLs and direct GGUF URLs.
4. **Generation.** Temperature and maximum output length, and a context length and timeout pair. A
   checkbox for thinking mode, off by default. Changes save as the field loses focus, with a small
   "Saved" line that fades after two seconds.
5. **About.** App version, whether the translator engine is compiled in, OCR availability, and the
   data folder path.

---

## 5. Motion

Motion responds to a person's action. It never plays on load and never runs on hover for decoration.

- Sheets slide up on phones and slide in from the right on desktop, 240 ms, ease-out.
- Top and bottom bars fade out 180 ms after a downward scroll in the Reader and return on an upward
  scroll or a tap in the middle of the text.
- Opening a book from the Library: the cover scales up slightly into the Reader header using a shared
  element transition where the View Transitions API is supported. Otherwise a 200 ms fade.
- Streaming translation fades each new paragraph in (200 ms).
- No section fades or slides in on page load. No card lifts on hover.
- All motion is off under `prefers-reduced-motion: reduce`, and the state change is shown instantly.

---

## 6. Copy

- Sentence case for all labels, headings and buttons.
- Buttons say what happens: "Start translating", "Add a book", "Stop translating", "Save without
  translating".
- No arrows in labels, no middle dots, no spaced em dashes. Use a comma, a line break or the words
  "to" and "of".
- Language direction is written as words: "French to English". Never "FR → EN".
- Errors state what happened and what to do next. They do not apologise.
- Empty states name the next action in one sentence.
- Helper text speaks to the reader directly ("Books are not translated into their own language").
- Ellipsis as `…` while something is in progress.

---

## 7. Responsive behaviour

| Breakpoint | Behaviour |
|---|---|
| > 760 px | Top bar with inline destinations. Library as two-column rows. Reader column centred with a 48 px side margin. Setup opens as a 420 px side panel. |
| ≤ 760 px | Bottom bar with two destinations. Library as single-column rows. Reader column with 22 px margin. Sheets are full-height bottom sheets. Top and bottom bars hide while reading. |
| ≤ 380 px | Cover width falls to 48 px. Reader title truncates to one line. |

Safe areas: the top bar pads `env(safe-area-inset-top)`, the bottom bar and every sheet pad
`env(safe-area-inset-bottom)`. Nothing interactive sits under a notch or the gesture bar.

Touch targets are at least 44 px tall. Paragraph actions use long-press on touch and never rely on
hover alone.

---

## 8. Components

| Component | Class contract | Notes |
|---|---|---|
| Destination link | `.dest`, `.dest[aria-current="page"]` | Bottom bar on phones, top bar on desktop. |
| Book row | `.book-row`, `.book-row.is-continue` | Full-width button. Cover, text column, progress line. |
| Cover | `.cover`, `.cover-typeset` | Fixed 3 px radius. Typeset covers use `--fill` and a 1 px rule. |
| Progress line | `.progress`, `.progress > span` | 3 px in rows, 6 px in the status sheet, 2 px at the top of the Reader. |
| Ring | `.ring` | 16 px in the top bar, 28 px in the status sheet. Uses `stroke-dasharray`. |
| Sheet | `.sheet`, `.sheet-scrim` | Bottom on phones, right side panel on desktop. Traps focus while open. |
| Button | `.btn`, `.btn-primary`, `.btn-quiet`, `.btn-danger` | Primary is accent fill, white text. Quiet is text with an underline on hover. Danger is text in `--danger` with a confirm step. Minimum height 44 px. |
| Field | `.field`, `.field-help` | Label above, helper below. No boxes around the whole field group. |
| Segmented | `.seg`, `.seg[aria-pressed="true"]` | Used for Translator choice and Line spacing. Shell colour fill for the selected option; no shadow. |
| Chip | `.chip` | Used only in the status sheet for the translator name. No chips in the Library or Reader. |
| Notice | `.notice`, `.notice.is-error`, `.notice.is-success` | A 2 px left rule in the state colour, text in `--text`. No tinted box. |
| Paragraph pair | `.pair`, `.pair-original`, `.pair-translation` | Translation is indented 1 em and set in `--translation-ink`. |
| Review note | `.review-note` | One line under a flagged original. |
| Toast | `.toast` | Bottom centre on desktop, above the bottom bar on phones. Auto-dismiss after 6 s. Used only for background events such as "Model downloaded". |

Section rules: inside a sheet, sections are separated by a 1 px `--rule` line and a title. There are
no cards in the app.

---

## 9. Accessibility

- Destinations use `<nav>` with `aria-current="page"`. Segmented controls use `aria-pressed`.
- Every icon-only button has an `aria-label`.
- `:focus-visible` shows a 2 px accent outline offset by 2 px. Outlines are never removed without a
  visible replacement.
- The reader column has `lang` set on each paragraph, so screen readers switch voices correctly.
- Translation ink and paper meet WCAG AA in every reader theme.
- State is never shown by colour alone. Flags carry text, complete and partial chapters carry a
  shape difference (filled, half, empty dot) plus a label in the accessible name, and the current
  chapter carries a bar plus `aria-current`.
- Sheets return focus to the control that opened them on close.
- Motion respects `prefers-reduced-motion`. The status ring still updates; only the animation is
  removed.

---

## 10. Anti-patterns

- Cards for books, paragraphs or settings sections.
- Cream or terracotta palettes, near-black with acid green, or any accent that reads as a default.
- Generated gradient covers or decorative gradient washes.
- Eyebrow labels above headings, all-caps labels, numbered step markers without a real sequence.
- Middle-dot meta strings and arrows in labels ("FR → EN").
- A floating pill that covers text.
- Motion on page load, hover lift on cards, or fade-and-slide entrances for sections.
- Bordered "original card and translation card" pairs, language badges beside paragraphs, or
  placeholder boxes for missing translations.
- Setup or models as top-level destinations.
- Monospace type for anything other than code.
- Raw hex colours or pixel radii in component templates. Use tokens.
- Hand-rolled hashing or crypto in TypeScript. Use Web Crypto (`crypto.subtle`), or the Rust `sha2`
  helpers natively.

---

## 11. Changes from v1

| v1 | v2 | Reason |
|---|---|---|
| Four tabs: Library, Read, Models, Settings | Two destinations plus a Setup sheet | Setup is used once per device. Reading is the main task. |
| Bordered cards throughout | Rules, tonal fills, and a shelf list | Cards made every screen look alike. |
| Blue accent and grey canvas | Verdigris accent on slate shell, paper reader | Distinct identity. Matches printed bilingual editions. |
| Segmented view switch and chapter `<select>` | Text control and a chapter sheet | Less chrome in the reading view. |
| Floating translation pill | Status in the top bar, details in a sheet | The pill covered text. |
| Save buttons on Settings | Live changes with a small "Saved" line | Fewer steps. Matches the reading settings. |
| Language rail and labelled paragraphs | Second ink, indent, and a running head | The bilingual pairing carries the design. |

### Enforcement updates for `check:design`

- Replace the four-tab shell check with the two-destination check in section 3.
- Add the `tokens-dark` block to the comparison, and check that its keys match `tokens`.
- Add the reader theme overrides to the allowed token set.
- Add to the banned legacy class list: `card`, `tab`, `section-head`, `lang-rail`, `pair-badge`,
  `para-pair`, `chapter-select`, `view-toggle`, `floating-pill`, `settings-card`, `more-card`.
- Add a check that no label text contains " → ", " · " or an all-caps run longer than three letters.
- Keep the existing check that bans raw hex values in component templates.

---

## 12. Change checklist

Before a UI change is done:

1. Tokens match between this file and `src/style.css` for both themes.
2. `pnpm check:design` passes.
3. `pnpm build` passes.
4. Both viewports are checked: desktop at 1440 × 1000 and phone at 390 × 844.
5. Each affected state is checked: empty, loading or in progress, success, error, disabled, paused.
6. Each reader theme is checked for translation contrast.
7. Reduced motion is checked on the affected screen.
8. No new colours, shadows, radii or type sizes are added outside the scales above. Add a token to
   this file first if something new is needed.

### Verification commands

```bash
pnpm build             # type check and production bundle
pnpm check:design      # this document's token and structure rules
pnpm dev               # browser preview with sample books
# deep links: http://localhost:1420/#library  #read/<bookId>  #setup/translator
```