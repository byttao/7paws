import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./permissions.css";

type Access = [boolean, boolean, boolean];
type Region = [number,number,number,number];
const panes = ["accessibility", "monitoring"];
const copy = {
  "zh-CN": {
    heading:"打字动画", names:["设备控制和数据访问","输入监控"],
    granted:"已生效", pending:"未生效", ready:"打字动画已就绪。",
    guide:"请选择 7paws AI。若升级后开关已打开却未生效，请重新授权，再重启猫咪。",
    partial:"还需开启「%s」。请选择 7paws AI，找不到时点「＋」添加。",
    restartHint:"权限已生效，正在连接键盘。若仍无动画，请重启猫咪。",
    error:"请从「系统设置 → 隐私与安全性」打开对应页面。",
    check:"重新检测", checking:"检测中…", restart:"重启猫咪", prompt:"设置打字动画", close:"收起提示",
    detail:"检测当前版本的可用权限。升级后如开关已打开仍未生效，请核对应用路径，重新确认授权并重启。",
  },
  "zh-TW": {
    heading:"打字動畫", names:["裝置控制與資料存取","輸入監控"],
    granted:"已生效", pending:"未生效", ready:"打字動畫已就緒。",
    guide:"請選擇 7paws AI。若更新後開關已開啟但未生效，請重新授權並重啟。",
    partial:"請開啟「%s」。選擇 7paws AI，找不到時按「＋」加入。",
    restartHint:"權限已生效，正在連接鍵盤。若仍無動畫，請重新啟動。",
    error:"請前往「系統設定 → 隱私權與安全性」開啟對應頁面。",
    check:"重新檢查", checking:"檢查中…", restart:"重新啟動", prompt:"設定打字動畫", close:"收起提示",
    detail:"這裡顯示目前版本可用的權限。升級後若開關已開啟仍未生效，請確認應用程式路徑、重新授權並重啟。",
  },
  en: {
    heading:"Typing animation", names:["Device Control & Data Access","Input Monitoring"],
    granted:"Active", pending:"Inactive", ready:"Typing animation is ready.",
    guide:"Choose 7paws AI. If enabled but inactive after an update, reauthorize and restart the pet.",
    partial:"Enable %s for 7paws AI. Use + if the app is missing.",
    restartHint:"Permissions active. Restart the pet if typing still doesn’t animate.",
    error:"Open System Settings → Privacy & Security.",
    check:"Check again", checking:"Checking…", restart:"Restart pet", prompt:"Set up typing", close:"Dismiss",
    detail:"These are the permissions available to this build. After updates, check the app path, reauthorize and relaunch if needed.",
  },
};
function labels() { return copy[document.documentElement.lang as keyof typeof copy] ?? copy.en; }
function supported() { return "__TAURI_INTERNALS__" in window && /Macintosh/.test(navigator.userAgent); }
const read = () => invoke<Access|null>("input_permissions");
const open = (index:number) => invoke("open_input_permission", {pane: panes[index]});
function watch(refresh:()=>void) {
  const update=()=>{ if(!document.hidden) refresh(); };
  new MutationObserver(update).observe(document.documentElement,{attributes:true,attributeFilter:["lang"]});
  window.addEventListener("focus",update);
  document.addEventListener("visibilitychange",update);
  void listen("cat-input-status", update).catch(()=>{});
  update();
}

export function includePrompt(button:HTMLButtonElement, regions:Region[]):Region[] {
  const box = button.parentElement!;
  if(box.classList.contains("hidden")) return regions;
  const r=box.getBoundingClientRect();
  if (!r.width || !r.height) return regions;
  return [[r.x/innerWidth,r.y/innerHeight,r.width/innerWidth,r.height/innerHeight], ...regions];
}

export function bindPrompt(button:HTMLButtonElement, sync:()=>void) {
  if (!supported()) return;
  const box=button.parentElement!;
  const close=document.getElementById("dismissPermission") as HTMLButtonElement;
  let dismissed=false, timer=0;
  function dismiss() {
    dismissed=true;
    window.clearTimeout(timer);
    box.classList.add("hidden");
    sync();
  }
  const update=async()=>{
    const status=await read().catch(()=>null);
    if(dismissed || !status || status.every(Boolean)) {box.classList.add("hidden");sync();return;}
    const t=labels();
    close.setAttribute("aria-label",t.close);
    button.textContent=t.prompt+" ›";
    button.setAttribute("aria-label",t.prompt);
    box.classList.remove("hidden");
    if (!timer) timer=window.setTimeout(dismiss,8000);
    sync();
  };
  close.onclick=dismiss;
  button.onclick=()=>{ dismiss(); void invoke("open_settings").catch(()=>{}); };
  watch(()=>void update());
}

export function attachGuide() {
  const scroll=document.querySelector<HTMLElement>(".menu-scroll");
  if (!scroll || !supported()) return;
  const section=document.createElement("section");
  section.className="menu-section access-guide";
  section.hidden=true;
  section.innerHTML='<div class="access-head"><strong></strong><button type="button"></button></div><p role="status"></p><div class="access-rows"></div><button type="button" class="btn access-restart"></button>';
  scroll.prepend(section);
  const head=section.querySelector("strong")!;
  const check=section.querySelector("button")!;
  const restart=section.querySelector<HTMLButtonElement>(".access-restart")!;
  const hint=section.querySelector("p")!;
  const rows=panes.map((_,i)=>{
    const row=document.createElement("button");
    row.type="button";
    row.innerHTML='<span></span><b></b>';
    section.querySelector(".access-rows")!.append(row);
    row.onclick=async()=>{
      row.disabled=true;
      try {
        await open(i);
        error=false;
        await update();
      } catch { error=true; hint.textContent=labels().error; }
      finally {row.disabled=false;}
    };
    return row;
  });
  let error=false, busy=false;
  async function update(){
    if(busy) return;
    busy=true;
    const t=labels();
    head.textContent=t.heading;
    restart.textContent=t.restart;
    head.title=hint.title=t.detail;
    check.textContent=t.check;
    try {
      const status=await read();
      if(!status){ section.hidden=true; return; }
      section.hidden=false;
      section.classList.toggle("ready",status.every(Boolean));
      const missing=panes.map((_,i)=>i).filter(i=>!status[i]);
      hint.textContent=error ? t.error : missing.length===2 ? t.guide :
        missing.length===1 ? t.partial.replace("%s",t.names[missing[0]]) : status[2] ? t.ready : t.restartHint;
      restart.hidden=status.every(Boolean);
      rows.forEach((row,i)=>{
        row.querySelector("span")!.textContent=t.names[i];
        row.querySelector("b")!.textContent=status[i] ? "✓ "+t.granted : t.pending+" ↗";
        row.classList.toggle("is-on",status[i]);
        row.setAttribute("aria-label",t.names[i]+" · "+(status[i]?t.granted:t.pending));
      });
    } catch { hint.textContent=t.error; section.hidden=false; }
    finally {busy=false;}
  }
  check.onclick=async()=>{ if(busy)return; error=false; check.disabled=true; hint.textContent=labels().checking;
    await new Promise(resolve=>setTimeout(resolve,200)); await update(); check.disabled=false; };
  restart.onclick=async()=>{restart.disabled=true;
    try {await invoke("restart_for_input");} catch {restart.disabled=false; hint.textContent=labels().restartHint;}};
  watch(()=>void update());
}
