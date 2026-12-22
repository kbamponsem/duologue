import { ref } from "vue";
import type { ShowToast, ToastKind, ToastMessage } from "./types";

export function useToast() {
  const toast = ref<ToastMessage | null>(null);
  let timer: number | undefined;

  const showToast: ShowToast = (text, kind: ToastKind = "info", ms = 6000) => {
    toast.value = { text, kind };
    window.clearTimeout(timer);
    timer = window.setTimeout(() => {
      toast.value = null;
    }, ms);
  };

  function clearToast() {
    window.clearTimeout(timer);
    toast.value = null;
  }

  return { toast, showToast, clearToast };
}
