"use strict";
const panel = $("article"), content = $("#markdown");
const native = window.__TAURI__.window.getCurrentWindow();
overlayScrollbar(content);
const form = $(".reply");
const box = replyBox(grow,() => window.refreshAnswer());
let version = 0, retry = false, shown, resized = false, room = 0;
window.refreshAnswer = async () => {
  const current = ++version;
  const {model,reply,draft,open,...state} = await invoke("answer_content");
  if (current !== version) return;
  retry = state.retry;
  $("#open").hidden = !open && !retry;
  $("#open span").textContent = retry ? "Retry" : "Open in " + open;
  $("#open svg").toggleAttribute("hidden",retry);
  $("#model").textContent = $("#model").title = model;
  const fresh = !shown || reply?.body !== shown.body || reply?.title !== shown.title;
  shown = reply;
  if (fresh) {
    if (reply) renderMarkdown(content,reply.html);
    content.scrollTop = 0;
    $("#copy").hidden = $(".scroll-area").hidden = !reply;
    panel.classList.toggle("ready",!!reply);
  }
  box.show(reply && draft);
  const title = reply ? box.status() || reply.title : "Answering…";
  if ($("#title").textContent !== title) $("#title").textContent = title;
  if (!fresh) return;
  room = form.hidden ? 0 : form.offsetHeight + 9;
  if (resized) return;
  const height = reply ? Math.max(192,content.scrollHeight + 136) + room : 100;
  await invoke("fit_answer",{height});
};
// A longer draft takes its space from the desktop, not from the answer.
function grow() {
  const extra = form.offsetHeight + 9 - room;
  if (!room || extra <= 0) return;
  room += extra;
  if (innerHeight + extra <= 600) invoke("fit_answer",{height:innerHeight + extra}).catch(() => {});
}
copyFeedback($("#copy"),() => shown.body);
const closeAnswer = open => invoke("close_answer",{open});
$(".close").onclick = () => closeAnswer(false);
$("#open").onclick = () => retry ? invoke("reply",{message:null}) : closeAnswer(true);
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
  edge.onmousedown = e => { if (e.button === 0) { resized = true; native.startResizeDragging(name); } };
  document.body.append(edge);
}
window.refreshAnswer();
