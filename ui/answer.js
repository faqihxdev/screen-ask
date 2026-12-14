"use strict";
const panel = $("article"), content = $("#markdown");
const native = window.__TAURI__.window.getCurrentWindow();
overlayScrollbar(content);
let version = 0;
window.refreshAnswer = async () => {
  const current = ++version;
  const [model,reply] = await invoke("answer_content");
  if (current !== version) return;
  $("#model").textContent = $("#model").title = model;
  if (reply) {
    $("#title").textContent = reply.title;
    // Only the native Markdown renderer supplies HTML. The raw reply is for copying.
    content.innerHTML = reply.html;
    for (const link of content.querySelectorAll("a")) {
      const url = link.href;
      link.removeAttribute("href");
      link.setAttribute("role","link");
      link.tabIndex = 0;
      link.title = url;
      link.onclick = () => invoke("open_link",{url});
      link.onkeydown = e => { if (e.key === "Enter" && !e.repeat) link.click(); };
    }
    for (const code of content.querySelectorAll("pre > code")) {
      const copy = document.createElement("button");
      copy.textContent = "Copy code";
      copyFeedback(copy,code.textContent);
      code.before(copy);
    }
    $("#copy").hidden = false;
    copyFeedback($("#copy"),reply.body);
    $(".scroll-area").hidden = false;
    panel.classList.add("ready");
  }
  const height = reply ? Math.max(192,content.scrollHeight + 136) : 100;
  await invoke("fit_answer",{height});
};
const closeAnswer = open => invoke("close_answer",{open});
$(".close").onclick = () => closeAnswer(false);
$("#open").onclick = () => closeAnswer(true);
document.onkeydown = e => { if (e.key === "Escape" && !e.repeat) closeAnswer(false); };
$("header").onmousedown = e => {
  if (e.button === 0 && !e.target.closest("button")) native.startDragging();
};
for (const [name,x,y] of [["North",0,-1],["South",0,1],["West",-1,0],["East",1,0],
    ["NorthWest",-1,-1],["NorthEast",1,-1],["SouthWest",-1,1],["SouthEast",1,1]]) {
  const edge = document.createElement("div");
  edge.dataset.resize = name;
  const inset = n => n < 0 ? "4px" : n > 0 ? "auto" : "20px";
  edge.style.inset = [y,-x,-y,x].map(inset).join(" ");
  if (x) edge.style.width = y ? "21px" : "11px";
  if (y) edge.style.height = x ? "21px" : "11px";
  edge.style.cursor = (y < 0 ? "n" : y ? "s" : "") + (x < 0 ? "w" : x ? "e" : "") + "-resize";
  edge.onmousedown = e => { if (e.button === 0) native.startResizeDragging(name); };
  document.body.append(edge);
}
window.refreshAnswer();
