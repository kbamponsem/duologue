export type ReaderTheme = "paper" | "linen" | "slate" | "ink";
export type ReaderTypeface = "serif" | "sans";
export type LineSpacing = "compact" | "comfortable" | "open";

export interface ReadingPrefs {
  /** Index into FONT_SCALES: 0 is smallest, 4 is largest. */
  fontSize: number;
  spacing: LineSpacing;
  typeface: ReaderTypeface;
  theme: ReaderTheme;
  justify: boolean;
}

export const FONT_SCALES = [0.9, 1.0, 1.08, 1.18, 1.28] as const;

export const READER_THEMES: { id: ReaderTheme; label: string; paper: string; ink: string; translation: string }[] = [
  { id: "paper", label: "Paper", paper: "#fcfbf7", ink: "#23211d", translation: "#7a5a2e" },
  { id: "linen", label: "Linen", paper: "#f4efe3", ink: "#2b2722", translation: "#6b4f22" },
  { id: "slate", label: "Slate", paper: "#222a27", ink: "#d7dcd8", translation: "#c9a36a" },
  { id: "ink", label: "Ink", paper: "#101512", ink: "#c9cfcb", translation: "#d0a26a" },
];

export const SPACINGS: { id: LineSpacing; label: string }[] = [
  { id: "compact", label: "Compact" },
  { id: "comfortable", label: "Comfortable" },
  { id: "open", label: "Open" },
];

export const DEFAULT_READING: ReadingPrefs = {
  fontSize: 2,
  spacing: "comfortable",
  typeface: "serif",
  theme: "paper",
  justify: true,
};

const KEY = "lector:reading";

export function loadReadingPrefs(): ReadingPrefs {
  try {
    const raw = localStorage.getItem(KEY);
    if (!raw) return { ...DEFAULT_READING };
    const parsed = JSON.parse(raw) as Partial<ReadingPrefs>;
    return {
      fontSize:
        typeof parsed.fontSize === "number"
          ? Math.min(FONT_SCALES.length - 1, Math.max(0, Math.round(parsed.fontSize)))
          : DEFAULT_READING.fontSize,
      spacing: SPACINGS.some((s) => s.id === parsed.spacing) ? (parsed.spacing as LineSpacing) : DEFAULT_READING.spacing,
      typeface: parsed.typeface === "sans" ? "sans" : "serif",
      theme: READER_THEMES.some((t) => t.id === parsed.theme) ? (parsed.theme as ReaderTheme) : DEFAULT_READING.theme,
      justify: parsed.justify !== false,
    };
  } catch {
    return { ...DEFAULT_READING };
  }
}

export function saveReadingPrefs(prefs: ReadingPrefs): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(prefs));
  } catch {
    /* storage unavailable */
  }
}

export interface BookPosition {
  chapterIndex: number;
  scrollY: number;
}

export function loadPosition(bookId: string): BookPosition {
  try {
    const raw = localStorage.getItem(`lector:pos:${bookId}`);
    if (!raw) return { chapterIndex: 0, scrollY: 0 };
    const parsed = JSON.parse(raw) as Partial<BookPosition>;
    return {
      chapterIndex: typeof parsed.chapterIndex === "number" ? Math.max(0, Math.round(parsed.chapterIndex)) : 0,
      scrollY: typeof parsed.scrollY === "number" ? Math.max(0, parsed.scrollY) : 0,
    };
  } catch {
    return { chapterIndex: 0, scrollY: 0 };
  }
}

export function savePosition(bookId: string, position: BookPosition): void {
  try {
    localStorage.setItem(`lector:pos:${bookId}`, JSON.stringify(position));
  } catch {
    /* storage unavailable */
  }
}

export type ViewMode = "both" | "original" | "translation";

export function loadViewMode(bookId: string): ViewMode {
  try {
    const value = localStorage.getItem(`lector:view:${bookId}`);
    if (value === "both" || value === "original" || value === "translation") return value;
  } catch {
    /* storage unavailable */
  }
  return "both";
}

export function saveViewMode(bookId: string, mode: ViewMode): void {
  try {
    localStorage.setItem(`lector:view:${bookId}`, mode);
  } catch {
    /* storage unavailable */
  }
}
