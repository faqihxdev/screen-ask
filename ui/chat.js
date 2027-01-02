"use strict";
const native = window.__TAURI__.window.getCurrentWindow();
const card = $("article"), list = $("#messages"), form = $("form"), box = $("textarea"), send = $("#send"), latest = $("#latest");
const picker = $("#picker"), pinButton = $("#pin"), attachButton = $("#attachCapture");
const pendingWrap = $("#pendingAttachment"), pendingThumb = $("#pendingThumb");
const resetScrollbar = overlayScrollbar(list);
const resetBoxScrollbar = overlayScrollbar(box);
const rows = new Map();
const COPY = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="12" height="13" rx="2"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v10a1 1 0 0 0 1 1h1"/></svg><span>Copy</span>';

let composing = new URLSearchParams(location.search).get("mode") === "ask";
window.ASK_MODE = composing;
let ready = false, loaded = false, drawing = false, stale = false, pinned = true, saving;
let picks = 0, unsent = 0, picking = Promise.resolve(), runs = null;
let sendingAsk = false, pendingImageRev = null, pendingReq = 0, resizing = 0;

const voice = createVoice({
  textarea: box,
  micButton: $("#mic"),
  meter: $("#voiceMeter"),
  sendWrap: $(".send-wrap"),
  errorEl: $("#voiceError"),
  isAutoSendMode: () => composing,
  hasOpenPicker: () => !picker.hidden || !!openPicker(),
  canStart: () => composing ? !sendingAsk : !form.hidden,
  onTextChange: () => {
    if (composing) $("form [role=alert]").hidden = true;
    update();
    if (!composing) {
      clearTimeout(saving);
      saving = setTimeout(keep, 300);
    }
  },
  onAutoSend: () => submit(),
});

function openPicker() {
  return [toolPicker, modelPicker].find(p => p.visible());
}
function layout() {
  if (composing) fitAskHeight();
}
window.onPickerToggle = () => {
  voice.onPickerChange();
  if (composing) requestAnimationFrame(fitAskHeight);
};

function naturalPickerHeight(el) {
  if (!el || el.hidden || getComputedStyle(el).display === "none") return 0;
  if (el.id === "picker") {
    const searchH = $("#picker .search").offsetHeight;
    const listH = Math.min(240, $("#projects").scrollHeight);
    const emptyEl = $("#picker > p");
    const emptyH = emptyEl.hidden ? 0 : emptyEl.offsetHeight;
    const hintH = $("#pickerHint").offsetHeight;
    return Math.min(360, searchH + listH + emptyH + hintH + 22);
  }
  if (el.id === "modelPicker") {
    const searchH = $("#modelPicker .search").offsetHeight;
    const listH = Math.min(192, $("#models").scrollHeight);
    const settingsEl = $("#settings");
    const settingsH = settingsEl.hidden ? 0 : settingsEl.scrollHeight;
    return Math.min(360, searchH + listH + settingsH + 20);
  }
  return Math.min(360, el.scrollHeight + 16);
}

function fitAskHeight() {
  if (!composing) return;
  cancelAnimationFrame(resizing);
  resizing = requestAnimationFrame(() => {
    if (!composing) return;
    const textH = Math.min(138, Math.max(32, box.scrollHeight));
    const footerH = $("form > footer").offsetHeight + 8;
    const routeEl = $("#route");
    const routeH = routeEl.hidden ? 0 : routeEl.offsetHeight;
    const voiceErrEl = $("#voiceError");
    const voiceErrH = voiceErrEl && !voiceErrEl.hidden ? voiceErrEl.offsetHeight + 6 : 0;
    const alertEl = $("form [role=alert]");
    const alertH = alertEl.hidden ? 0 : alertEl.offsetHeight + 10;
    const pickerH = Math.max(
      naturalPickerHeight(picker),
      naturalPickerHeight($("#toolPicker")),
      naturalPickerHeight($("#modelPicker")),
    );
    const needed = 25 + textH + footerH + routeH + voiceErrH + alertH + (pickerH ? pickerH + 10 : 0);
    const target = Math.max(118, Math.min(540, Math.ceil(needed) + 26));
    invoke("ask_resize", { height: target }).catch(() => {});
  });
}

const add = (parent,tag,name) => {
  const node = document.createElement(tag);
  if (name) node.className = name;
  parent.append(node);
  return node;
};

// The app only says that there is something new. Asking for it here lets a slow page skip ahead.
window.refreshChat = async () => {
  if (composing) return;
  stale = true;
  if (drawing) return;
  drawing = true;
  try {
    await styled;
    while (stale && !composing) {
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

async function drawPendingImage(rev) {
  if (rev == null) {
    pendingReq++;
    pendingImageRev = null;
    pendingWrap.hidden = true;
    pendingThumb.width = 0;
    return;
  }
  if (rev === pendingImageRev) return;
  const req = ++pendingReq;
  pendingImageRev = rev;
  pendingWrap.hidden = false;
  try {
    const raw = await invoke("chat_pending_image");
    if (req !== pendingReq || pendingImageRev !== rev) return;
    const bitmap = await createImageBitmap(new Blob([raw]));
    if (req !== pendingReq || pendingImageRev !== rev) {
      bitmap.close();
      return;
    }
    const scale = Math.min(1, 160 / bitmap.height);
    pendingThumb.width = Math.max(1, Math.round(bitmap.width * scale));
    pendingThumb.height = Math.max(1, Math.round(bitmap.height * scale));
    pendingThumb.getContext("2d").drawImage(bitmap, 0, 0, pendingThumb.width, pendingThumb.height);
    bitmap.close();
  } catch {
    if (req !== pendingReq) return;
    pendingWrap.hidden = true;
    pendingImageRev = null;
    update();
  }
}

function draw(chat) {
  $("#title").textContent = $("#title").title = chat.title;
  $("#place").textContent = chat.place;
  pinButton.setAttribute("aria-pressed", Boolean(chat.pinned));
  pinButton.title = pinButton.ariaLabel = chat.pinned ? "Unpin chat" : "Pin chat on top";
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
  attachButton.disabled = !ready;
  box.placeholder = ready ? (chat.image_rev != null ? "Add a note, or press Enter to send" : "Reply") : "Reply after this answer";
  if (!loaded) box.value = chat.draft;
  drawPendingImage(chat.image_rev ?? null);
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
new ResizeObserver(() => { if (pinned && !composing) toBottom(); }).observe(list);

function update() {
  box.style.height = "auto";
  box.style.height = box.scrollHeight + "px";
  resetBoxScrollbar();
  if (composing) {
    send.disabled = sendingAsk || !box.value.trim();
    fitAskHeight();
  } else {
    send.disabled = !ready || (!box.value.trim() && pendingImageRev == null);
    if (pinned) toBottom();
  }
}
const keep = () => {
  clearTimeout(saving);
  if (composing) return Promise.resolve();
  return invoke("chat_draft",{text:box.value}).catch(() => {});
};
box.oninput = () => {
  if (composing) $("form [role=alert]").hidden = true;
  update();
  if (!composing) {
    clearTimeout(saving);
    saving = setTimeout(keep,300);
  }
};
async function submitAsk() {
  voice.cancel();
  const message = box.value.trim();
  if (!composing || sendingAsk || !message) return;
  $("form [role=alert]").hidden = true;
  sendingAsk = send.disabled = true;
  try {
    const target = {...routes.selection(), model: modelPicker.selection()};
    const result = await invoke("ask_submit", {message, target});
    if (result?.morphed) {
      if (!picker.hidden) routes.close();
      openPicker()?.close();
      composing = false;
      window.ASK_MODE = false;
      sendingAsk = false;
      history.replaceState(null, "", "chat.html");
      card.classList.remove("composing");
      box.value = "";
      box.setAttribute("aria-label", "Reply");
      send.setAttribute("aria-label", "Send reply");
      send.title = "Send reply (Enter)";
      loaded = false;
      await window.refreshChat();
      loaded = true;
      update();
      (form.hidden ? list : box).focus();
    }
  } catch (error) {
    sendingAsk = false;
    update();
    const alert = $("form [role=alert]");
    alert.hidden = false;
    alert.textContent = /available model/i.test(String(error)) ? String(error) : /refresh projects/i.test(String(error))
      ? "Choose another destination or refresh projects from the menu."
      : "Couldn’t send your question. Try again.";
    fitAskHeight();
  }
}
async function submit() {
  if (composing) return submitAsk();
  voice.cancel();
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
  if (e.target.closest("button,textarea,input,.scroll-thumb,#modelPicker,#picker,#toolPicker,[role=option]")) return;
  if (composing && e.button === 0) {
    native.startDragging();
    return;
  }
  e.preventDefault();
  box.focus();
};

const close = async () => {
  voice.cancel();
  if (composing) {
    invoke("ask_close");
    return;
  }
  await keep();
  invoke("chat_close");
};
$(".close").onclick = close;
$("#open").onclick = () => invoke("chat_open");
pinButton.onclick = () => {
  const next = pinButton.getAttribute("aria-pressed") !== "true";
  invoke("chat_pin", { pinned: next }).catch(() => {});
};
attachButton.onclick = () => {
  voice.cancel();
  if (!attachButton.disabled) invoke("chat_capture").catch(() => {});
};
$("#clearAttachment").onclick = () => invoke("chat_clear_image").catch(() => {});
$("#toScreen").onclick = () => {
  voice.cancel();
  invoke("ask_to_capture", { draft: box.value }).catch(() => {});
};

document.onkeydown = e => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "F5") {
    e.preventDefault();
    return;
  }
  if (composing) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "r") {
      e.preventDefault();
      openPicker()?.close();
      if (!e.repeat && !sendingAsk) routes.resumeLast();
      return;
    }
    if ((e.ctrlKey || e.metaKey) && ["k","t"].includes(e.key.toLowerCase())) {
      e.preventDefault();
      if (!e.repeat) (e.key.toLowerCase() === "k" ? routes.open : toolPicker.toggle)();
      return;
    }
    if (!picker.hidden) return routes.key(e);
    if (openPicker()) return openPicker().handle(e);
    if (e.key === "Escape" && !e.repeat) {
      if (voice.handleEscape()) { e.preventDefault(); return; }
      close();
    }
    return;
  }
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === "r") {
    e.preventDefault();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "c" && !form.hidden && ready) {
    e.preventDefault();
    if (!e.repeat) {
      voice.cancel();
      invoke("chat_capture").catch(() => {});
    }
    return;
  }
  if (modelPicker.visible()) return modelPicker.handle(e);
  if (e.key === "Escape" && !e.repeat) {
    if (voice.handleEscape()) { e.preventDefault(); return; }
    close();
  }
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
  edge.onmousedown = e => { if (e.button === 0 && !composing) native.startResizeDragging(name); };
  document.body.append(edge);
}

(async () => {
  if (composing) {
    card.classList.add("composing");
    form.hidden = false;
    modelPicker.setMode("ask");
    const refit = () => { if (composing) fitAskHeight(); };
    const ro = new ResizeObserver(refit);
    const mo = new MutationObserver(refit);
    for (const el of [picker, $("#toolPicker"), $("#modelPicker"), $("#projects"), $("#models"), $("#settings"), $("#voiceMeter"), $("#voiceError")]) {
      if (!el) continue;
      ro.observe(el);
      mo.observe(el, { childList: true, subtree: true, attributes: true, attributeFilter: ["hidden"] });
    }
    const { tools, tool, refresh, auto_listen } = await invoke("ask_metadata");
    toolPicker.load(tools, tool);
    await styled;
    update();
    box.focus();
    await voice.ready;
    if (auto_listen) voice.start();
    await invoke("ask_ready");
    modelPicker.start();
    if (refresh) routes.refresh(tools.find(t => t.id === "t3"));
    return;
  }
  await voice.ready;
  await window.refreshChat();
  loaded = true;
  (form.hidden ? list : box).focus();
  invoke("chat_ready");
})();
