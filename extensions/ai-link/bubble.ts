// Render plain text only. A server may also send a single legacy notification line.
const labels = /^(Codex|DSH|Hub) · (执行中|等待授权|等待回答|本轮已结束(?: · 待处理)?|执行失败)$/;
const duration = /^(?:不到1秒|(?:\d+小时)?(?:\d+分)?\d+秒)$/;

function line(parent: HTMLElement, value: string, style: string) {
  const el = document.createElement("span");
  el.style.cssText = style;
  el.textContent = value;
  parent.append(el);
  return el;
}

function clamp(lines: number) {
  return "display:-webkit-box;-webkit-line-clamp:" + lines +
    ";-webkit-box-orient:vertical;overflow:hidden;overflow-wrap:anywhere;";
}

export function paint(textEl: HTMLElement, text: string, needsAttention = false) {
  const [header, ...body] = text.split("\n");
  const match = labels.exec(header);
  if (!match) {
    textEl.textContent = text;
    return;
  }
  const color = needsAttention || match[2].startsWith("等待") ? "#975618" : match[2] === "执行失败" ? "#a4392f"
    : match[2] === "执行中" ? "#365f95" : "#2c705b";
  textEl.replaceChildren();
  const top = line(textEl, "", "display:flex;align-items:center;justify-content:space-between;gap:4px;line-height:18px");
  line(top, header, "flex:none;font-size:12px;font-weight:650;color:" + color);
  let message = body.join(" ");
  // The compatibility line starts with a quoted thread and optional labeled fields.
  const thread = /^「(.+?)」(?: · |$)/.exec(message);
  if (thread) message = message.slice(thread[0].length);
  const project = /^项目 (.+?)(?: · (?=耗时 |摘要 )|$)/.exec(message);
  if (project) message = message.slice(project[0].length);
  const time = /^耗时 (.+?)(?: · (?=摘要 )|$)/.exec(message);
  if (time && duration.test(time[1])) {
    line(top, time[1], "font-size:11px;color:#6e6557;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;font-variant-numeric:tabular-nums");
    message = message.slice(time[0].length);
  }
  if (thread) {
    line(textEl, thread[1], clamp(2) + "margin-top:4px;font-size:13px;font-weight:650;line-height:18px;text-wrap:balance");
  }
  if (project) {
    line(textEl, "项目 · " + project[1],
      "display:block;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;color:#716654;font-size:11px;line-height:16px;margin-top:2px");
  }
  if (message) {
    const detailed = !!(thread || project || time);
    if (detailed) message = message.replace(/^摘要 /, "");
    const divider = thread || project ? "border-top:1px solid var(--line);padding-top:5px;" : "";
    const summary = line(textEl, "", "display:block;margin-top:6px;" + divider);
    line(summary, message, clamp(needsAttention ? 3 : detailed ? 5 : 8) + "font-size:12px;line-height:18px");
  }
}
