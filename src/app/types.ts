import type { SetupSection } from "../components/SetupSheet.vue";

export type Dest = "library" | "read";
export type ToastKind = "info" | "error";

export interface ToastMessage {
  text: string;
  kind: ToastKind;
}

export interface PendingImport {
  fileName: string;
  base64: string;
  sizeBytes: number;
  mime: string;
}

export type ShowToast = (text: string, kind?: ToastKind, ms?: number) => void;

export const SETUP_SECTIONS: SetupSection[] = ["languages", "translator", "model", "generation", "about"];
