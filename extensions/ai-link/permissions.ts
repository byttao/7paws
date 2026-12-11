import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./permissions.css";

type Access = [boolean, boolean, boolean];
type Region = [number,number,number,number];
const panes = ["accessibility", "monitoring"];
const copy = {
  "zh-CN": ["打字动画", "设备控制和数据访问", "输入监控", "打开", "已开启", "在系统设置中打开 7paws AI 的开关。找不到时点「＋」添加应用。", "打字动画已就绪", "授权后请退出并重新打开 7paws AI。", "无法跳转，请打开「系统设置 → 隐私与安全性」。", "检测中…", "查看权限", "重新检测"],
  "zh-TW": ["打字動畫", "裝置控制與資料存取", "輸入監控", "開啟", "已開啟", "在系統設定中開啟 7paws AI。找不到時按「＋」加入。", "打字動畫已就緒", "授權後請結束並重新開啟 7paws AI。", "請前往「系統設定 → 隱私權與安全性」。", "檢查中…", "查看權限", "重新檢查"],
  "en": ["Typing animation", "Device Control & Data Access", "Input Monitoring", "Open", "Allowed", "Enable 7paws AI in System Settings. Use + if it’s missing.", "Typing animation is ready.", "Quit and reopen 7paws AI to start typing animation.", "Open System Settings → Privacy & Security.", "Checking…", "Permissions", "Check again"],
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
  void listen("cat-input-status",update).catch(()=>{});
  update();
}

export function includePrompt(button:HTMLButtonElement, regions:Region[]):Region[] {
  if(button.classList.contains("hidden")) return regions;
  const r=button.getBoundingClientRect();
  if (!r.width || !r.height) return regions;
  return [[r.x/innerWidth,r.y/innerHeight,r.width/innerWidth,r.height/innerHeight], ...regions];
}

export function bindPrompt(button:HTMLButtonElement, sync:()=>void) {
  if (!supported()) return;
  let next=-1;
  const update=async()=>{
    const status=await read().catch(()=>null);
    const t=labels();
    button.classList.toggle("hidden",!status || status.every(Boolean));
    next=status ? status.slice(0,2).indexOf(false) : -1;
    const title=next<0 ? t[10] : t[next+1];
    button.textContent=next<0 ? title+" ›" : t[3]+" "+title+" ↗";
    button.setAttribute("aria-label",button.textContent);
    button.title=t[0]+" · "+title;
    sync();
  };
  button.onclick=async()=>{
    try {
      if(next>=0) await open(next);
      else await invoke("open_settings");
    } catch { await invoke("open_settings").catch(()=>{}); }
  };
  watch(()=>void update());
}

export function attachGuide() {
  const scroll=document.querySelector<HTMLElement>(".menu-scroll");
  if (!scroll || !supported()) return;
  const section=document.createElement("section");
  section.className="menu-section access-guide";
  section.hidden=true;
  section.innerHTML='<div class="access-head"><strong></strong><button type="button"></button></div><p role="status"></p><div class="access-rows"></div>';
  scroll.prepend(section);
  const head=section.querySelector("strong")!;
  const check=section.querySelector("button")!;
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
      } catch { error=true; hint.textContent=labels()[8]; }
      finally {row.disabled=false;}
    };
    return row;
  });
  let error=false;
  let busy=false;
  async function update(){
    if(busy) return;
    busy=true;
    const t=labels();
    head.textContent=t[0]; check.textContent=t[11];
    try {
      const status=await read();
      if(!status){ section.hidden=true; return; }
      section.hidden=false;
      section.classList.toggle("ready",status.every(Boolean));
      hint.textContent=error ? t[8] : !status[0] || !status[1] ? t[5] : status[2] ? t[6] : t[7];
      rows.forEach((row,i)=>{
        row.querySelector("span")!.textContent=t[i+1];
        row.querySelector("b")!.textContent=status[i] ? "✓ "+t[4] : t[3]+" ↗";
        row.classList.toggle("is-on",status[i]);
        row.setAttribute("aria-label",t[3]+" "+t[i+1]);
      });
    } catch { hint.textContent=t[8]; section.hidden=false; }
    finally {busy=false;}
  }
  check.onclick=()=>{error=false; hint.textContent=labels()[9]; void update();};
  watch(()=>void update());
}
