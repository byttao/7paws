// The normal reminder window supplies position, transparency and timeout.
export function paint(textEl: HTMLElement, text: string) {
  const [header, ...body] = text.split("\n");
  const match = /^(Codex|DSH|Hub) · (执行中|等待授权|等待回答|本轮已结束|执行失败)$/.exec(header);
  if (!match) {
    textEl.textContent = text;
    return;
  }
  const title = document.createElement("strong");
  title.style.display = "block";
  title.style.fontSize = "12px";
  title.style.color = match[2].startsWith("等待") ? "#975618" : match[2] === "执行失败" ? "#a4392f"
    : match[2] === "执行中" ? "#365f95" : "#2c705b";
  title.textContent = header;
  textEl.replaceChildren(title);
  if (body.length) {
    const message = document.createElement("span");
    message.style.cssText = "display:-webkit-box;-webkit-line-clamp:8;-webkit-box-orient:vertical;overflow:hidden;margin-top:4px";
    message.textContent = body.join(" ");
    textEl.append(message);
  }
}
