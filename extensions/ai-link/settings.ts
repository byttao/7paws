import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./settings.css";

type Status = { state: string; enabled: boolean; configured: boolean };
type Labels = Record<string, string>;
const zh: Labels = {
  title: "AI 任务通知", import: "导入配对文件并连接", toggle: "接收通知",
  missing: "从主机导入此设备的 JSON 配对文件。", disabled: "通知已关闭",
  ready: "已连接 · 只接收通知", connecting: "正在连接…",
  auth: "认证失败，请重新配对", offline: "连接中断，正在重试",
  handshake: "连接失败，请检查地址和证书", invalid: "配对文件无效",
  permissions: "请将配置文件权限设为 600", tls_required: "局域网连接需使用 wss",
  save: "无法保存配对文件", failed: "操作失败，请重试",
};
const en: Labels = {
  title: "AI notifications", import: "Import profile & connect", toggle: "Receive alerts",
  missing: "Import this device’s pairing JSON from Hub.", disabled: "Notifications off",
  ready: "Connected · Read only", connecting: "Connecting…",
  auth: "Pair again to authenticate", offline: "Offline · Retrying",
  handshake: "Check address and certificate", invalid: "Invalid profile",
  permissions: "Set file permissions to 600", tls_required: "LAN requires wss",
  save: "Could not save profile", failed: "Try again",
};
const tw: Labels = {
  title: "AI 任務通知", import: "匯入配對檔案並連線", toggle: "接收通知",
  missing: "從主機匯入此裝置的 JSON 配對檔案。", disabled: "通知已關閉",
  ready: "已連線 · 只接收通知", connecting: "正在連線…",
  auth: "驗證失敗，請重新配對", offline: "連線中斷，正在重試",
  handshake: "請檢查位址和憑證", invalid: "配對檔案無效",
  permissions: "請將設定檔權限設為 600", tls_required: "區域網路需使用 wss",
  save: "無法儲存配對檔案", failed: "操作失敗，請重試",
};

function attach(anchor: Element) {
  const section = document.createElement("section");
  section.className = "menu-section ai-link";
  section.innerHTML = `
    <div class="menu-label"></div>
    <label class="toggle-row"><span></span><input type="checkbox" disabled /></label>
    <div class="custom-row"><button type="button" class="btn ghost"></button></div>
    <input type="file" accept=".json,application/json" hidden />
    <div role="status" class="menu-hint mcp-hint"></div>`;
  anchor.after(section);
  const heading = section.querySelector<HTMLElement>(".menu-label")!;
  const label = section.querySelector("span")!;
  const button = section.querySelector("button")!;
  const picker = section.querySelector<HTMLInputElement>("input[type=file]")!;
  const toggle = section.querySelector<HTMLInputElement>("input[type=checkbox]")!;
  const detail = section.querySelector<HTMLElement>("[role=status]")!;
  let status: Status = { state: "disabled", enabled: false, configured: false };
  let problem = "";
  function render() {
    const lang = document.documentElement.lang;
    const strings = lang === "en" ? en : lang === "zh-TW" ? tw : zh;
    heading.textContent = strings.title;
    label.textContent = strings.toggle;
    button.textContent = strings.import;
    toggle.checked = status.enabled;
    toggle.disabled = !status.configured;
    const state = problem || (!status.configured && status.state === "disabled" ? "missing" : status.state);
    detail.textContent = strings[state] ?? strings.failed;
    detail.classList.toggle("success", state === "ready");
    detail.classList.toggle("error", !["missing", "disabled", "connecting", "ready"].includes(state));
  }
  async function refresh() {
    try { status = await invoke<Status>("ai_link_status"); }
    catch { status.state = "failed"; }
    render();
  }
  async function save(profile: string | null, enabled: boolean) {
    button.disabled = toggle.disabled = true;
    try {
      await invoke("ai_link_configure", { profile, enabled });
      problem = "";
      status = { state: enabled ? "connecting" : "disabled", configured: true, enabled };
      await refresh();
    } catch (err) {
      problem = typeof err === "string" && Object.hasOwn(zh,err) ? err : "failed";
    } finally {
      button.disabled = false;
      render();
    }
  }
  function modal(open: boolean) { void invoke("set_settings_modal", { open }).catch(() => {}); }
  button.onclick = () => { modal(true); picker.click(); };
  picker.oncancel = () => modal(false);
  picker.onchange = async () => {
    modal(false);
    const file = picker.files?.[0];
    picker.value = "";
    if (!file) return;
    try {
      if (file.size > 8192) throw new Error();
      await save(await file.text(), true);
    } catch { problem = "invalid"; render(); }
  };
  toggle.onchange = () => void save(null, toggle.checked);
  new MutationObserver(render).observe(document.documentElement, { attributes: true, attributeFilter: ["lang"] });
  render();
  void listen<Status>("ai-link-status", ({ payload }) => {
    status = payload;
    render();
  }).then(refresh).catch(() => {
    void refresh();
    window.setInterval(() => { if (!document.hidden && !button.disabled) void refresh(); }, 3000);
  });
  window.addEventListener("focus", () => void refresh());
}

const mcp = document.getElementById("mcpLocation")?.closest(".menu-section");
if (mcp && "__TAURI_INTERNALS__" in window) attach(mcp);
