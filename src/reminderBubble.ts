import "./style.css";
import { paint } from "../extensions/ai-link/bubble";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { resolveLanguage, setLanguage, t } from "./i18n";

const isTauri = "__TAURI_INTERNALS__" in window || "__TAURI__" in window;
const card = document.querySelector(".reminder-card") as HTMLDivElement;
const textEl = document.getElementById("reminderText") as HTMLParagraphElement;
type Bubble = { text: string; timeout_ms: number | null; id: number };
let hideTimer = 0;

function applyLanguage() {
  setLanguage(resolveLanguage(null));
  document.title = t("app.reminderTitle");
}

function render(bubble: Bubble) {
  paint(textEl, bubble.text);
  // Layout is synchronous here, so it also works before the window is shown.
  const height = Math.ceil(card.offsetHeight);
  if (isTauri) {
    void invoke("show_reminder_bubble_ready", { height }).catch(() => undefined);
  }
  if (hideTimer) window.clearTimeout(hideTimer);
  if (bubble.timeout_ms !== null && isTauri) {
    hideTimer = window.setTimeout(() => {
      void invoke("expire_local_reminder", { id: bubble.id }).catch(() => undefined);
    }, bubble.timeout_ms);
  }
}

async function boot() {
  applyLanguage();
  if (!isTauri) {
    render({ text: new URLSearchParams(location.search).get("text") ?? t("reminder.demoText"), timeout_ms: null, id: 0 });
    return;
  }
  let updated = false;
  await listen<Bubble>("reminder-bubble", (ev) => {
    updated = true;
    render(ev.payload);
  });
  const text = await invoke<Bubble | null>("get_reminder_text").catch(() => null);
  if (!updated && text) render(text);
}

void boot();