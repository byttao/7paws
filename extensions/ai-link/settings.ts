import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./settings.css";

type Status = { state: string; enabled: boolean; configured: boolean; address: string };
type Action =
  | { kind: "pair"; address: string; code: string }
  | { kind: "move"; address: string }
  | { kind: "toggle"; enabled: boolean };
const zh = {
  title: "AI 任务通知", toggle: "接收通知", host: "主机 IP", password: "8 位授权码",
  pair: "配对并连接", repair: "重新配对", move: "保存新地址", cancel: "取消", loading: "正在读取…",
  missing: "在主机上生成授权码，输入主机 IP 和授权码。", disabled: "通知已关闭",
  ready: "已连接 · 只接收通知", connecting: "正在连接…", checking: "正在验证主机和设备…",
  moved: "同一台主机更换 IP 后，保存新地址即可。", moving: "正在验证新地址…",
  address: "请输入局域网 IPv4 地址或 127.0.0.1，可附端口。", code: "请输入 8 位数字授权码。",
  wrong_code: "授权码不正确，请核对后重试。", expired: "授权码已过期，请在主机重新生成。",
  locked: "尝试次数过多，请稍后再试。", unavailable: "主机暂未开启配对，请检查主机。",
  used: "授权码已使用，请生成新码。", protocol: "配对响应异常，请检查主机版本。",
  auth: "此设备未获授权，请重新配对。", offline: "连接中断，正在重试。",
  pair_offline: "连不上主机，请检查 IP 和局域网连接。", invalid: "连接信息无效，请重新配对。",
  handshake: "连接失败，请检查主机。", pinned_handshake: "无法验证主机，请检查 IP 或重新配对。",
  permissions: "无法安全读取设备凭据，请重新配对。", tls_required: "局域网连接需要重新配对。",
  ca_invalid: "主机证书无效，请重新配对。", ca_expired: "证书过期或尚未生效，请核对时间。",
  kept: "保留原连接设置。", busy: "正在处理，请稍后重试。", save: "无法保存连接信息。", failed: "操作失败，请重试。",
};
type Labels = Record<keyof typeof zh, string>;
const en: Labels = {
  title: "AI notifications", toggle: "Receive alerts", host: "Host IP", password: "8-digit code",
  pair: "Pair and connect", repair: "Pair again", move: "Save new IP", cancel: "Cancel", loading: "Loading…",
  missing: "Generate a code on Hub. Enter its IP and the code here.", disabled: "Notifications off",
  ready: "Connected · Read only", connecting: "Connecting…", checking: "Verifying host and device…",
  moved: "If this host moves, just save its new IP.", moving: "Verifying new IP…",
  address: "Enter a LAN IPv4 address or 127.0.0.1, optionally with a port.", code: "Enter an 8-digit code.",
  wrong_code: "Incorrect code. Check and retry.", expired: "Code expired. Generate a new one on Hub.",
  locked: "Too many attempts. Try again later.", unavailable: "Check that pairing is enabled on Hub.",
  used: "Code already used. Generate another.", protocol: "Unexpected response. Check your Hub version.",
  auth: "Device not authorized. Pair again.", offline: "Offline · Retrying",
  pair_offline: "Check the host IP and network.", invalid: "Invalid connection settings. Pair again.",
  handshake: "Check the host and retry.", pinned_handshake: "Cannot verify host. Check its IP or pair again.",
  permissions: "Cannot read device credentials safely. Pair again.", tls_required: "Pair again to connect on this network.",
  ca_invalid: "Invalid host certificate. Pair again.", ca_expired: "Check the clock or renew the host certificate.",
  kept: "Previous settings kept.", busy: "Busy. Try again shortly.", save: "Could not save settings.", failed: "Try again.",
};
const tw: Labels = {
  title: "AI 任務通知", toggle: "接收通知", host: "主機 IP", password: "8 位授權碼",
  pair: "配對並連線", repair: "重新配對", move: "儲存新位址", cancel: "取消", loading: "正在讀取…",
  missing: "在主機產生授權碼，輸入主機 IP 和授權碼。", disabled: "通知已關閉",
  ready: "已連線 · 只接收通知", connecting: "正在連線…", checking: "正在驗證主機和裝置…",
  moved: "同一台主機更換 IP 後，儲存新位址即可。", moving: "正在驗證新位址…",
  address: "請輸入區域網路 IPv4 位址或 127.0.0.1，可附連接埠。", code: "請輸入 8 位數字授權碼。",
  wrong_code: "授權碼不正確，請核對後重試。", expired: "授權碼已過期，請在主機重新產生。",
  locked: "嘗試次數過多，請稍後再試。", unavailable: "主機暫未開啟配對，請檢查主機。",
  used: "授權碼已使用，請產生新碼。", protocol: "配對回應異常，請檢查主機版本。",
  auth: "此裝置未獲授權，請重新配對。", offline: "連線中斷，正在重試。",
  pair_offline: "無法連線至主機，請檢查 IP 和區域網路。", invalid: "連線資訊無效，請重新配對。",
  handshake: "連線失敗，請檢查主機。", pinned_handshake: "無法驗證主機，請檢查 IP 或重新配對。",
  permissions: "無法安全讀取裝置憑證，請重新配對。", tls_required: "區域網路連線需要重新配對。",
  ca_invalid: "主機憑證無效，請重新配對。", ca_expired: "憑證過期或尚未生效，請核對時間。",
  kept: "保留原連線設定。", busy: "處理中，請稍後重試。", save: "無法儲存連線資訊。", failed: "操作失敗，請重試。",
};
const key = (state: unknown): keyof Labels =>
  typeof state === "string" && Object.hasOwn(zh, state) ? state as keyof Labels : "failed";
const displayAddress = (address: string) => address.replace(/:17654$/, "");

function attach(anchor: Element) {
  const section = document.createElement("section");
  section.className = "menu-section ai-link";
  section.innerHTML = `
    <div class="menu-label"></div>
    <label class="toggle-row" hidden><span></span><input type="checkbox" disabled /></label>
    <form autocomplete="off">
      <label class="ai-field"><span></span><input type="text" spellcheck="false" maxlength="21"
        aria-describedby="ai-status" placeholder="192.168.1.10" autocomplete="off" required /></label>
      <label class="ai-field"><span></span><input type="password" inputmode="numeric" maxlength="16"
        placeholder="•••• ••••" autocomplete="off" aria-describedby="ai-status" required /></label>
      <div class="ai-actions"><button type="submit" class="btn" disabled></button>
      <button type="button" class="btn ghost" hidden></button></div>
    </form>
    <div role="status" id="ai-status" class="menu-hint mcp-hint"></div>`;
  anchor.after(section);
  const form = section.querySelector("form")!;
  const [heading, toggleLabel, hostLabel, codeLabel] = section.querySelectorAll<HTMLElement>(".menu-label, label > span");
  const [toggle, host, code] = section.querySelectorAll<HTMLInputElement>("input");
  const [submit, change] = section.querySelectorAll<HTMLButtonElement>("button");
  const detail = section.querySelector<HTMLElement>("[role=status]")!;
  let status: Status = { state: "loading", enabled: false, configured: false, address: "" };
  let problem: keyof Labels | null = null;
  let saving: Action["kind"] | null = null;
  let pairingAgain = false;
  let generation = 0;
  function render() {
    const lang = document.documentElement.lang;
    const t = lang === "en" ? en : lang === "zh-TW" ? tw : zh;
    const pairing = !status.configured || pairingAgain;
    const locked = Boolean(saving) || status.state === "loading";
    const moved = status.configured && host.value.trim() !== displayAddress(status.address);
    heading.textContent = t.title;
    toggleLabel.textContent = t.toggle;
    hostLabel.textContent = t.host;
    codeLabel.textContent = t.password;
    submit.textContent = pairing ? t.pair : t.move;
    change.textContent = pairingAgain ? t.cancel : t.repair;
    change.hidden = !status.configured;
    toggle.parentElement!.hidden = !status.configured;
    code.parentElement!.hidden = !pairing;
    code.disabled = !pairing || locked;
    toggle.checked = status.enabled;
    toggle.disabled = locked || pairingAgain;
    host.disabled = change.disabled = locked;
    submit.disabled = locked || (!pairing && !moved);
    const state = saving ? saving === "move" ? "moving" : "checking"
      : problem || (pairing && (status.state === "disabled" || pairingAgain) ? "missing"
        : moved && !pairing ? "moved" : key(status.state));
    detail.textContent = t[state] + (problem && status.configured && !saving ? " " + t.kept : "");
    detail.classList.toggle("success", state === "ready");
    detail.classList.toggle("error", !["missing","disabled","loading","checking","moving","moved","connecting","ready"].includes(state));
  }
  function accept(next: Status) {
    if (next.address !== status.address || status.state === "loading") host.value = displayAddress(next.address);
    status = next;
    render();
  }
  async function refresh() {
    const id = ++generation;
    try {
      const next = await invoke<Status>("ai_link_status");
      if (id === generation) accept(next);
    } catch { status.state = "failed"; render(); }
  }
  async function save(operation: Action) {
    if (saving) return;
    saving = operation.kind;
    problem = null;
    code.value = "";
    render();
    try {
      await invoke("ai_link_change", { operation });
      pairingAgain = false;
      await refresh();
      host.value = displayAddress(status.address);
    } catch (err) {
      problem = err === "offline" ? "pair_offline" : key(err);
    } finally {
      saving = null;
      render();
    }
  }
  form.onsubmit = (event) => {
    event.preventDefault();
    const address = host.value.trim();
    if (saving || submit.disabled) return;
    if (status.configured && !pairingAgain) return void save({kind:"move",address});
    const digits = code.value.replace(/[ -]/g, "");
    if (!/^[0-9]{8}$/.test(digits)) { problem = "code"; render(); code.focus(); return; }
    void save({kind:"pair",address,code:digits});
  };
  change.onclick = () => {
    pairingAgain = !pairingAgain;
    problem = null;
    code.value = "";
    if (!pairingAgain) host.value = displayAddress(status.address);
    render();
    if (pairingAgain) code.focus();
  };
  host.oninput = code.oninput = () => { problem = null; render(); };
  toggle.onchange = () => void save({kind:"toggle",enabled:toggle.checked});
  new MutationObserver(render).observe(document.documentElement, { attributes: true, attributeFilter: ["lang"] });
  render();
  void listen<Status>("ai-link-status", ({ payload }) => {
    generation++;
    accept(payload);
  }).then(refresh).catch(() => {
    void refresh();
    window.setInterval(() => { if (!document.hidden && !saving) void refresh(); }, 3000);
  });
  window.addEventListener("focus", () => { if (!saving) void refresh(); });
  window.addEventListener("pagehide", () => { code.value = ""; });
}

const mcp = document.getElementById("mcpLocation")?.closest(".menu-section");
if (mcp && "__TAURI_INTERNALS__" in window) attach(mcp);
