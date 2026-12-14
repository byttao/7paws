import "./style.css";
import { paint } from "../extensions/ai-link/bubble";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { resolveLanguage, setLanguage, t } from "./i18n";

const isTauri = "__TAURI_INTERNALS__" in window || "__TAURI__" in window;
const stack = document.querySelector<HTMLDivElement>(".reminder-stack")!;
const template = document.querySelector<HTMLTemplateElement>("#reminderCard")!;

type Bubble = { text: string; timeout_ms: number | null; id: number; needs_attention: boolean };
let hideTimer = 0;
let timedId: number | undefined;

function render(bubbles: Bubble[]) {
  stack.replaceChildren();
  for (const bubble of [...bubbles].reverse()) {
    const card = template.content.firstElementChild!.cloneNode(true) as HTMLDivElement;
    const text = card.querySelector<HTMLElement>(".reminder-text")!;
    paint(text, bubble.text, bubble.needs_attention);
    const acknowledge = card.querySelector<HTMLButtonElement>(".reminder-ack")!;
    acknowledge.textContent = t("reminder.acknowledge");
    acknowledge.hidden = !bubble.needs_attention;
    acknowledge.onclick = async () => {
      acknowledge.disabled = true;
      if (!isTauri) {
        card.remove();
        return;
      }
      await invoke<boolean>("acknowledge_attention", { id: bubble.id }).catch(() => false);
      acknowledge.disabled = false;
    };
    stack.append(card);
  }
  if (!isTauri || !bubbles.length) return;
  const height = Math.ceil(stack.scrollHeight - 32); // Exclude the outer padding.
  void invoke("show_reminder_bubble_ready", { height }).then(() => {
    stack.scrollTop = stack.scrollHeight;
  }).catch(() => undefined);
  const timed = bubbles.find(bubble => bubble.timeout_ms !== null);
  if (timedId === timed?.id) return;
  timedId = timed?.id;
  window.clearTimeout(hideTimer);
  if (timed) {
    hideTimer = window.setTimeout(() => {
      void invoke("expire_local_reminder", { id: timed.id }).catch(() => undefined);
    }, timed.timeout_ms ?? 0);
  }
}

async function boot() {
  setLanguage(resolveLanguage(null));
  document.title = t("app.reminderTitle");
  if (!isTauri) {
    const params = new URLSearchParams(location.search);
    render([{
      text: params.get("text") ?? t("reminder.demoText"),
      timeout_ms: null,
      id: 0,
      needs_attention: params.get("attention") === "1",
    }]);
    return;
  }
  let updated = false;
  await listen<Bubble[]>("reminder-bubble", (ev) => {
    updated = true;
    render(ev.payload);
  });
  const bubbles = await invoke<Bubble[]>("get_reminder_text").catch(() => []);
  if (!updated) render(bubbles);
}

void boot();
