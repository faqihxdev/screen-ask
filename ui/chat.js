"use strict";
const native = window.__TAURI__.window.getCurrentWindow();
const list = $("#messages"), form = $("form"), box = $("textarea"), send = $("#send"), latest = $("#latest");
const resetScrollbar = overlayScrollbar(list);
overlayScrollbar(box);
const rows = new Map();
const COPY = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="12" height="13" rx="2"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v10a1 1 0 0 0 1 1h1"/></svg><span>Copy</span>';
let ready = false, loaded = false, drawing = false, stale = false, pinned = true, saving, picks = 0, unsent = 0, picking = Promise.resolve(), runs = null;

const add = (parent,tag,name) => {
  const node = document.createElement(tag);
  if (name) node.className = name;
  parent.append(node);
  return node;
};

// The app only says that there is something new. Asking for it here lets a slow page skip ahead.
window.refreshChat = async () => {
  stale = true;
  if (drawing) return;
  drawing = true;
  try {
    await styled;
    while (stale) {
      stale = false;
      const known = Object.fromEntries([...rows].map(([id,row]) => [id,row.rev]));
      const before = picks, chat = await invoke("chat_content",{known});
      draw(chat);
      // An answer from before the last pick has the model from before it too.
      if (before === picks && !unsent) modelPicker.follow(runs = chat.model,pickModel);
    }
  } finally {
    drawing = false;
  }
};

function pickModel(model) {
  picks++;
  unsent++;
  picking = picking.then(() => invoke("chat_model",{model})).then(() => true,() => false).then(taken => {
    picks++;
    unsent--;
    if (taken) runs = model;
    else if (!unsent) modelPicker.follow(runs,pickModel);
    window.refreshChat();
    return taken;
  });
}
// A question never goes out with another model than the one just picked.
async function dispatch(command,args) {
  if (unsent && !await picking) throw new Error("Model unavailable");
  return invoke(command,args);
}

function draw(chat) {
  $("#title").textContent = $("#title").title = chat.title;
  $("#place").textContent = chat.place;
  $("#open").hidden = !chat.open;
  $("#open").ariaLabel = $("#open").title = "Open in " + chat.open;
  $("#cut").hidden = !chat.cut;
  const below = list.scrollHeight - list.scrollTop, first = rows.keys().next().value;
  const kept = new Set(chat.items.map(item => item.id));
  for (const [id,row] of rows) if (!kept.has(id)) {
    row.node.remove();
    rows.delete(id);
  }
  let before = $("#cut");
  for (const {id,rev,body} of chat.items) {
    let row = rows.get(id);
    if (!row) rows.set(id,row = message(id,body.agent));
    if (body) fill(row,rev,body);
    if (before.nextSibling !== row.node) before.after(row.node);
    before = row.node;
  }
  if (!pinned && chat.items[0]?.id !== first) {
    list.scrollTop = list.scrollHeight - below;
    resetScrollbar();
  }
  follow();
  const last = rows.get(chat.items.at(-1)?.id);
  const status = last?.working ? "Working" : last?.said || (last?.agent ? "Reply finished" : "");
  if ($("#status").textContent !== status) $("#status").textContent = status;
  form.hidden = !chat.converses;
  ready = chat.ready;
  box.placeholder = ready ? "Reply" : "Reply after this answer";
  if (!loaded) box.value = chat.draft;
  update();
}

function message(id,agent) {
  const node = document.createElement("section");
  node.className = agent ? "reply" : "asked";
  const row = {id,node,agent,copied:"",images:add(node,"div","images")};
  const said = agent ? node : add(node,"div","said");
  row.text = add(said,"div",agent ? "text markdown" : "text");
  row.activity = add(node,"p","activity");
  add(row.activity,"i");
  row.step = add(row.activity,"span");
  row.note = add(node,"div","note");
  row.reason = add(row.note,"p");
  row.again = add(row.note,"button");
  row.again.onclick = () => {
    row.again.disabled = true;
    dispatch("chat_retry",{id}).catch(() => { row.again.disabled = false; });
  };
  row.copy = add(said,"button","copy");
  row.copy.innerHTML = COPY;
  row.copy.title = agent ? "Copy reply as Markdown" : "Copy question";
  copyFeedback(row.copy,() => row.copied);
  return row;
}

function fill(row,rev,{agent,text,html,images,activity,note,button}) {
  row.rev = rev;
  row.copied = text;
  row.working = activity != null;
  row.said = note;
  if (agent) renderMarkdown(row.text,html);
  else row.text.textContent = text;
  row.activity.hidden = !row.working;
  row.step.textContent = row.step.title = activity ?? "";
  row.note.hidden = !note;
  row.note.classList.toggle("quiet",!button);
  row.reason.textContent = note;
  row.again.textContent = button;
  row.again.hidden = !button;
  row.again.disabled = false;
  row.copy.hidden = !text;
  row.images.hidden = !images;
  for (let n = row.images.childElementCount; n < images; n++) thumbnail(row,n);
}

async function thumbnail({id,images},n) {
  const button = add(images,"button");
  button.type = "button";
  try {
    const image = await createImageBitmap(new Blob([await invoke("chat_image",{id,n})]));
    const scale = Math.min(1,1400 / image.width);
    const canvas = add(button,"canvas");
    canvas.width = Math.max(1,image.width * scale);
    canvas.height = Math.max(1,image.height * scale);
    const context = canvas.getContext("2d");
    context.imageSmoothingQuality = "high";
    context.drawImage(image,0,0,canvas.width,canvas.height);
    image.close();
    const enlarge = large => {
      button.classList.toggle("large",large);
      button.ariaLabel = button.title = large ? "Make the capture smaller" : "Enlarge the capture";
    };
    enlarge(false);
    button.onclick = () => enlarge(!button.classList.contains("large"));
  } catch {
    const gone = document.createElement("span");
    gone.className = "gone";
    gone.textContent = "Image no longer kept";
    button.replaceWith(gone);
  }
}

function toBottom() {
  pinned = true;
  list.scrollTop = list.scrollHeight;
  resetScrollbar();
}
function follow() { latest.hidden = pinned; }
list.addEventListener("scroll",() => {
  pinned = list.scrollHeight - list.scrollTop - list.clientHeight < 40;
  follow();
});
latest.onclick = () => { toBottom(); follow(); };
new ResizeObserver(() => { if (pinned) toBottom(); }).observe(list);

function update() {
  box.style.height = "auto";
  box.style.height = box.scrollHeight + "px";
  send.disabled = !ready || !box.value.trim();
  if (pinned) toBottom();
}
const keep = () => {
  clearTimeout(saving);
  return invoke("chat_draft",{text:box.value}).catch(() => {});
};
box.oninput = () => {
  update();
  clearTimeout(saving);
  saving = setTimeout(keep,300);
};
async function submit() {
  if (send.disabled) return;
  const message = box.value;
  box.value = "";
  clearTimeout(saving);
  update();
  pinned = true;
  try {
    await dispatch("chat_send",{message});
  } catch {
    box.value = message + box.value;
    update();
    keep();
  }
}
box.onkeydown = e => {
  if (e.isComposing || e.keyCode === 229 || e.key !== "Enter" || e.shiftKey) return;
  e.preventDefault();
  if (!e.repeat) submit();
};
form.onsubmit = e => { e.preventDefault(); submit(); };
form.onmousedown = e => {
  if (e.target.closest("button,textarea,.scroll-thumb,#modelPicker")) return;
  e.preventDefault();
  box.focus();
};

const close = async () => {
  await keep();
  invoke("chat_close");
};
$(".close").onclick = close;
$("#open").onclick = () => invoke("chat_open");
document.onkeydown = e => {
  if (modelPicker.visible() && !e.isComposing && e.keyCode !== 229) return modelPicker.handle(e);
  if (e.key === "Escape" && !e.repeat && !e.isComposing && e.keyCode !== 229) close();
};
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

(async () => {
  await window.refreshChat();
  loaded = true;
  (form.hidden ? list : box).focus();
  invoke("chat_ready");
})();
