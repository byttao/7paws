import { invoke } from "@tauri-apps/api/core";
import "./timing.css";

type Timing = { task: number; reminder: number };
const defaults: Timing = { task: 8, reminder: 10 };
const labels = {
  "zh-CN": ["气泡停留时间", "任务结果", "定时提醒", "秒", "恢复默认", "执行中显示 3 秒，待处理提示保留到处理完成。", "已保存，下次弹出时生效", "保存失败，请重试", "正在读取…", "读取失败，点击重试"],
  "zh-TW": ["氣泡停留時間", "任務結果", "定時提醒", "秒", "恢復預設", "執行中顯示 3 秒，待處理提示保留至處理完畢。", "已儲存，下次顯示時生效", "儲存失敗，請重試", "正在讀取…", "讀取失敗，按此重試"],
  en: ["Bubble duration", "Task results", "Reminders", "s", "Reset", "Progress lasts 3 seconds. Requests stay until resolved.", "Saved for the next bubble", "Could not save. Try again.", "Loading…", "Could not load. Retry"],
};
const strings = () => labels[document.documentElement.lang as keyof typeof labels] ?? labels.en;

export function attachTiming() {
  const menu = document.querySelector(".menu-scroll");
  if (!menu || !("__TAURI_INTERNALS__" in window)) return;
  const el = document.createElement("section");
  el.className = "menu-section timing";
  el.innerHTML = '<div class="timing-head"><strong></strong><button type="button"></button></div><div class="timing-fields"></div><p role="status"></p>';
  menu.prepend(el);
  const head = el.querySelector("strong")!;
  const reset = el.querySelector("button")!;
  const note = el.querySelector("p")!;
  const fields = el.querySelector(".timing-fields")!;
  const rows = (["task","reminder"] as const).map((key) => {
    const row = document.createElement("label");
    row.innerHTML = '<span></span><output></output><input type="range" min="3" max="60" step="1" disabled>';
    fields.append(row);
    return { key, title: row.querySelector("span")!, value: row.querySelector("output")!, input: row.querySelector("input")! };
  });
  let current = { ...defaults };
  let saved = { ...defaults };
  let mode: "loading" | "ready" | "failed" = "loading";
  let feedback = 5;
  let timer = 0;
  let write = Promise.resolve();
  let serial = 0;

  function render() {
    const t = strings();
    head.textContent = t[0];
    reset.textContent = mode === "failed" ? t[9] : t[4];
    reset.disabled = mode === "loading";
    note.textContent = mode === "loading" ? t[8] : mode === "failed" ? "" : t[feedback];
    note.classList.toggle("failed", feedback === 7);
    rows.forEach(({key,title,value,input},index) => {
      title.textContent = t[index+1];
      const seconds = current[key];
      value.textContent = seconds + " " + t[3];
      input.disabled = mode !== "ready";
      input.value = String(seconds);
      input.setAttribute("aria-label", t[index+1]);
      input.setAttribute("aria-valuetext", value.textContent);
      input.style.setProperty("--progress", ((seconds - 3) / 57 * 100) + "%");
    });
  }
  async function load() {
    mode = "loading";
    render();
    try {
      saved = await invoke<Timing>("bubble_timing", { value: null });
      current = { ...saved };
      mode = "ready";
    } catch { mode = "failed"; }
    render();
  }
  function commit() {
    const value = { ...current };
    const id = ++serial;
    window.clearTimeout(timer);
    write = write.then(async () => {
      try {
        saved = await invoke<Timing>("bubble_timing", { value });
        if (id !== serial) return;
        feedback = 6;
        timer = window.setTimeout(() => { feedback = 5; render(); }, 1600);
      } catch {
        if (id !== serial) return;
        current = { ...saved };
        feedback = 7;
      }
      render();
    });
  }
  for (const {key,input} of rows) {
    input.oninput = () => { current[key] = input.valueAsNumber; feedback = 5; render(); };
    input.onchange = commit;
  }
  reset.onclick = () => {
    if (mode === "failed") { void load(); return; }
    current = { ...defaults };
    render();
    commit();
  };
  new MutationObserver(render).observe(document.documentElement, {attributes:true,attributeFilter:["lang"]});
  void load();
}
