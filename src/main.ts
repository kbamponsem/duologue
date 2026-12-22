import { createApp } from "vue";
import App from "./App.vue";
import "./style.css";

// Optional manual theme override for previews: ?theme=light or ?theme=dark.
// Without it the shell follows the system colour scheme.
const theme = new URLSearchParams(window.location.search).get("theme");
if (theme === "light" || theme === "dark") {
  document.documentElement.dataset.theme = theme;
}

// Mobile WebView hardening: the interface is already sized for the device, so
// pinch zoom, two-finger gestures and double-tap zoom are disabled.
document.addEventListener("gesturestart", (event) => event.preventDefault());
document.addEventListener("dblclick", (event) => event.preventDefault(), { passive: false });
document.addEventListener(
  "touchmove",
  (event) => {
    if (event.touches.length > 1) event.preventDefault();
  },
  { passive: false },
);

createApp(App).mount("#app");
