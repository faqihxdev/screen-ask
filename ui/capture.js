"use strict";
const surface = $("main"), box = $("#selection"), marks = $("#marks");
const form = $("form"), promptBox = $("textarea"), picker = $("section");
const toolbar = $("nav"), size = $("#size");
const resetPromptScrollbar = overlayScrollbar(promptBox);
const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, hi));
const px = value => value + "px";
const openPicker = () => [toolPicker,modelPicker].find(p => p.visible());
let width, height;
let rect, gesture, tool = null, sending = false;
const edits = [];
let ready = false, restoreTimer, copyTimer, press;
let lastArea = null, inkEditedLast = false, initialDraft = null, attachTitle = null;
let frameWidth, frameHeight;

const voice = createVoice({
  textarea: promptBox,
  micButton: $("#mic"),
  meter: $("#voiceMeter"),
  sendWrap: $(".send-wrap"),
  errorEl: $("#voiceError"),
  isAutoSendMode: () => false,
  canStart: () => ready && !!rect && !form.hidden && !sending,
  onTextChange: () => {
    inkEditedLast = false;
    $("[role=alert]").hidden = true;
    updateSendState();
    promptBox.style.height = "auto";
    promptBox.style.height = px(promptBox.scrollHeight);
    resetPromptScrollbar();
    layout();
  },
});
const sx = () => width / frameWidth, sy = () => height / frameHeight;
const whole = () => rect && rect.w === frameWidth && rect.h === frameHeight;
function bounds() {
  const x = Math.round(rect.x * sx()), y = Math.round(rect.y * sy());
  return [x, y, Math.round((rect.x + rect.w) * sx()) - x, Math.round((rect.y + rect.h) * sy()) - y];
}
function positionTools() {
  toolbar.style.left = "";
  toolbar.style.top = "";
  if (!rect || whole()) return;
  const {x,y,w,h} = rect;
  const bar = toolbar.getBoundingClientRect();
  if (y+h < 155 && y < bar.bottom+14 && x < bar.right && x+w > bar.left) {
    toolbar.style.top = px(y+h+16);
    return;
  }
  if (![y,y+h].some(v => v >= bar.top-14 && v <= bar.bottom+14)) return;
  const half = bar.width / 2;
  const gap = half + 15;
  const center = innerWidth / 2;
  const safe = [center, x-gap, x+gap, x+w-gap, x+w+gap]
    .filter(v => v >= half+12 && v <= innerWidth-half-12 &&
      Math.abs(v-x) >= gap && Math.abs(v-x-w) >= gap)
    .sort((a,b) => Math.abs(a-center)-Math.abs(b-center));
  if (safe.length) toolbar.style.left = px(safe[0]);
  else toolbar.style.top = px(y+h < 155 ? y+h+16 : y+16);
}
function positionSize() {
  const {x,y,w,h} = rect;
  size.hidden = !gesture || !!tool || w < 4 || h < 4;
  if (size.hidden) return;
  const [, ,rw,rh] = bounds();
  const label = rw + " × " + rh;
  if (size.value !== label) size.value = label;
  // Tabular digits keep the badge the same width between digit-count changes.
  if (gesture.digits !== label.length) {
    gesture.digits = label.length;
    gesture.badge = size.getBoundingClientRect();
  }
  const {width:bw,height:bh} = gesture.badge;
  const gap = 12, margin = 6;
  const right = frameWidth-bw-margin, bottom = frameHeight-bh-margin;
  const left = clamp(x,margin,right), top = clamp(y,margin,bottom);
  const end = clamp(x+w-bw,margin,right);
  const low = clamp(y+h-bh,margin,bottom);
  const candidates = [
    [left,y-bh-gap],[end,y-bh-gap],
    [left,y+h+gap],[end,y+h+gap],
    [x+w+gap,top],[x-bw-gap,top],
    [x+w+gap,low],[x-bw-gap,low]
  ];
  if (w >= bw+gap*2 && h >= bh+gap*2) {
    candidates.push([x+gap,y+gap],[x+gap,y+h-bh-gap]);
  }
  const bar = gesture.bar;
  const spot = candidates.find(([a,b]) =>
    a >= margin && a <= right && b >= margin && b <= bottom &&
    (!bar || a+bw+margin <= bar.left || a >= bar.right+margin ||
      b+bh+margin <= bar.top || b >= bar.bottom+margin));
  if (!spot) { size.hidden = true; return; }
  size.style.left = px(spot[0]);
  size.style.top = px(spot[1]);
}
function layout() {
  if (!gesture) positionTools();
  if (!rect) return;
  const {x,y,w,h} = rect;
  Object.assign(box.style, { left:px(x), top:px(y), width:px(w), height:px(h) });
  for (const edit of edits) if (edit.mask) positionMask(edit);
  box.classList.toggle("full", whole());
  box.classList.toggle("tiny", w < 40 || h < 40);
  positionSize();
  if (form.hidden) return;
  const fw = form.offsetWidth, fh = form.offsetHeight;
  let left = clamp(x + (w-fw)/2, 12, innerWidth-fw-12);
  const reserve = Math.max(fh, Math.min(150, innerHeight*.24)+72);
  const toolbarBottom = toolbar.getBoundingClientRect().bottom;
  const under = Math.max(toolbarBottom+12, y+h+14);
  let top;
  if (under+reserve <= innerHeight-12) top = under;
  else if (y-reserve-14 >= toolbarBottom+12) top = y-fh-14;
  else if (x+w+14+fw <= innerWidth-12 || x-fw-14 >= 12) {
    left = x+w+14+fw <= innerWidth-12 ? x+w+14 : x-fw-14;
    top = clamp(y, toolbarBottom+12, innerHeight-reserve-12);
  } else {
    top = innerHeight-fh-20;
    if (!whole() && y+h >= top-10 && y+h <= top+fh+10) top = y+h-fh-20;
  }
  Object.assign(form.style, { left:px(left), top:px(top) });
  const below = innerHeight-top-fh-20;
  for (const panel of [picker,$("#toolPicker"),$("#modelPicker")]) {
    const above = top-20-(panel === picker ? toolbarBottom : 0);
    const up = above > below;
    const compact = panel.id === "modelPicker" && Math.max(above,below) < 310;
    panel.style.maxHeight = px(compact ? Math.min(innerHeight-24,365) : Math.min(421,Math.max(above,below)));
    panel.style.top = compact ? px((innerHeight-Math.min(innerHeight-24,365))/2-top) :
      up ? "auto" : "calc(100% + 8px)";
    panel.style.bottom = up && !compact ? "calc(100% + 8px)" : "auto";
  }
}
function visibleStroke(line) {
  const [, ,w,h] = bounds();
  const radius = 3.5*sx();
  // A pen segment can cross the crop even when both endpoints are outside.
  return line.some(([x,y],i) => {
    const [a,b] = line[Math.max(0,i-1)];
    let start = 0, end = 1;
    for (const [origin,delta,limit] of [[a,x-a,w],[b,y-b,h]]) {
      if (!delta) {
        if (origin < -radius || origin > limit+radius) return false;
        continue;
      }
      const near = (-radius-origin)/delta, far = (limit+radius-origin)/delta;
      start = Math.max(start,Math.min(near,far));
      end = Math.min(end,Math.max(near,far));
      if (start > end) return false;
    }
    return true;
  });
}
// Store masks in display pixels so moving the crop never moves a redaction.
function clippedMask([left,top,right,bottom]) {
  const [x,y,w,h] = bounds();
  const l = Math.max(0,left-x), t = Math.max(0,top-y);
  const r = Math.min(w,right-x), b = Math.min(h,bottom-y);
  return l < r && t < b ? [l,t,r,b] : null;
}
function positionMask({mask,element}) {
  const [left,top,right,bottom] = mask;
  Object.assign(element.style,{
    left:px(left/sx()-rect.x), top:px(top/sy()-rect.y),
    width:px((right-left)/sx()), height:px((bottom-top)/sy())
  });
}
function drawMask(e) {
  const {x,y} = gesture;
  const [ox,oy,w,h] = bounds();
  const left = clamp(Math.floor(Math.min(x,e.clientX)*sx()),ox,ox+w-1);
  const top = clamp(Math.floor(Math.min(y,e.clientY)*sy()),oy,oy+h-1);
  const right = clamp(Math.ceil(Math.max(x,e.clientX)*sx()),left+1,ox+w);
  const bottom = clamp(Math.ceil(Math.max(y,e.clientY)*sy()),top+1,oy+h);
  const edit = edits.at(-1);
  edit.mask = [left,top,right,bottom];
  positionMask(edit);
}
function visibleEdit(edit) {
  if (edit.line) return visibleStroke(edit.line);
  if (edit.arrow) return visibleStroke(edit.arrow);
  return !!clippedMask(edit.mask);
}
function tools() {
  $("#annotations").hidden = !rect;
  $("#undo").disabled = !rect || !edits.some(visibleEdit);
  for (const [id, state] of [["area",!whole()],["full",whole()],["pen",tool==="pen"],["arrow",tool==="arrow"],["redact",tool==="redact"]]) {
    $("#"+id).setAttribute("aria-pressed", Boolean(state));
  }
  box.classList.toggle("drawing",!!tool);
  $("#help").hidden = !!rect;
  box.hidden = form.hidden = !rect;
}
function anchorInk(from, to) {
  const dx = ((from?.x || 0) - (to?.x || 0)) * sx();
  const dy = ((from?.y || 0) - (to?.y || 0)) * sy();
  for (const edit of edits) {
    const pts = edit.line || edit.arrow;
    if (!pts) continue;
    for (const p of pts) {
      p[0] += dx;
      p[1] += dy;
    }
  }
}
function select(next) {
  if (!ready) return;
  anchorInk(rect, next);
  rect = next;
  tool = null;
  marks.width = 0;
  if (rect && edits.length) redraw();
  tools();
  if (rect && initialDraft && !promptBox.value) {
    promptBox.value = initialDraft;
    initialDraft = null;
    promptBox.oninput();
  }
  updateSendState();
  layout();
  (rect ? promptBox : surface).focus();
}
function strokePath(ctx, drawPath, added) {
  ctx.lineCap = ctx.lineJoin = "round";
  const layers = [["black",7],["white",4]];
  if (added) layers.reverse();
  for (const [color,weight] of layers) {
    ctx.globalCompositeOperation = added && color === "black" ? "destination-over" : "source-over";
    ctx.strokeStyle = color;
    ctx.lineWidth = weight*sx();
    drawPath();
    ctx.stroke();
  }
  ctx.globalCompositeOperation = "source-over";
}
function paint(points, added) {
  const ctx = marks.getContext("2d");
  strokePath(ctx, () => {
    ctx.beginPath();
    ctx.moveTo(...points[0]);
    for (const [x,y] of points.slice(1)) ctx.lineTo(x,y);
    if (points.length === 1) ctx.lineTo(points[0][0]+0.01, points[0][1]);
  }, added);
}
function paintArrow([[x0,y0],[x1,y1]]) {
  const dx = x1 - x0, dy = y1 - y0, len = Math.hypot(dx, dy);
  if (len < 0.5) return;
  const angle = Math.atan2(dy, dx), scale = sx();
  const head = Math.max(6 * scale, Math.min(14 * scale, len * 0.55));
  const spread = 0.49;
  const lx = x1 - head * Math.cos(angle - spread), ly = y1 - head * Math.sin(angle - spread);
  const rx = x1 - head * Math.cos(angle + spread), ry = y1 - head * Math.sin(angle + spread);
  const ctx = marks.getContext("2d");
  strokePath(ctx, () => {
    ctx.beginPath();
    ctx.moveTo(x0, y0);
    ctx.lineTo(x1, y1);
    ctx.moveTo(lx, ly);
    ctx.lineTo(x1, y1);
    ctx.lineTo(rx, ry);
  }, false);
}
function redraw() {
  if (!edits.some(edit => edit.line || edit.arrow)) {
    marks.width = 0;
    return;
  }
  const [, ,w,h] = bounds();
  marks.width = w;
  marks.height = h;
  for (const edit of edits) {
    if (edit.line) paint(edit.line);
    else if (edit.arrow) paintArrow(edit.arrow);
  }
}
function undo() {
  const index = edits.findLastIndex(visibleEdit);
  if (index < 0) return;
  edits.splice(index,1)[0].element?.remove();
  redraw();
  tools();
  promptBox.focus();
}
function leaveTool() {
  tool = null;
  tools();
  layout();
  (rect ? promptBox : surface).focus();
}
$("#area").onclick = () => whole() ? select(lastArea) : leaveTool();
$("#full").onclick = () => {
  if (whole()) return leaveTool();
  lastArea = rect;
  select({x:0,y:0,w:frameWidth,h:frameHeight});
};
function toggleControls() {
  clearTimeout(restoreTimer);
  const hidden = document.body.classList.toggle("clear");
  $("#restore").hidden = !hidden;
  if (hidden) {
    surface.focus();
    restoreTimer = setTimeout(() => { $("#restore").hidden = true; }, 1800);
  } else (rect ? promptBox : surface).focus();
}
$("#hide").onclick = toggleControls;
document.addEventListener("pointerdown", e => { press = e.target.closest("button") ? [e.clientX,e.clientY] : null; }, true);
document.addEventListener("click", e => {
  if (e.detail && press && Math.hypot(e.clientX-press[0],e.clientY-press[1]) > 5) {
    e.preventDefault();
    e.stopImmediatePropagation();
    if (rect) promptBox.focus();
  }
}, true);
for (const id of ["pen","arrow","redact"]) $("#"+id).onclick = () => {
  if (tool === id) return leaveTool();
  tool = id;
  tools();
  promptBox.focus();
};
$("#undo").onclick = undo;
$("#copy").onclick = () => copyCrop();
$("#close").onclick = () => {
  voice.cancel();
  invoke("cancel");
};
function point(e) {
  return [(e.clientX-rect.x)*sx(), (e.clientY-rect.y)*sy()];
}
surface.onpointerdown = e => {
  if (gesture || e.button !== 0 || !ready) return;
  e.preventDefault();
  $("#restore").hidden = true;
  if (!picker.hidden) { routes.close(); return; }
  if (openPicker()) { openPicker().close(); return; }
  const inside = box.contains(e.target);
  if (tool && !inside) return;
  if (!tool && whole()) return;
  surface.setPointerCapture(e.pointerId);
  const edge = e.target.dataset.edge;
  const mode = tool || (edge ? "resize" : inside ? "move" : "new");
  gesture = {mode, x:e.clientX, y:e.clientY, old:rect, id:e.pointerId};
  if (edge) {
    gesture.x = rect.x + (edge.endsWith("w") ? rect.w : 0);
    gesture.y = rect.y + (edge.startsWith("n") ? rect.h : 0);
  }
  if (mode === "redact") {
    const element = document.createElement("div");
    element.className = "mask";
    $(".ink").append(element);
    edits.push({element});
    drawMask(e);
  } else if (mode === "pen") {
    edits.push({line:[point(e)]});
    if (edits.length === 1 || !marks.width) redraw();
    else paint(edits.at(-1).line);
  } else if (mode === "arrow") {
    const p = point(e);
    edits.push({arrow:[p, p]});
    redraw();
  } else {
    if (!document.body.classList.contains("clear")) gesture.bar = toolbar.getBoundingClientRect();
    if (mode === "new") {
      rect = null;
      box.hidden = true;
      marks.width = 0;
    }
    form.hidden = $("#help").hidden = true;
  }
};
surface.onpointermove = e => {
  if (!gesture || e.pointerId !== gesture.id) return;
  const {x,y,old,mode} = gesture;
  const a = clamp(e.clientX,0,frameWidth), b = clamp(e.clientY,0,frameHeight);
  if (mode === "redact") return drawMask(e);
  if (mode === "pen") {
    const line = edits.at(-1).line;
    const p = point(e);
    if (Math.hypot(p[0]-line.at(-1)[0], p[1]-line.at(-1)[1]) < 1) return;
    line.push(p);
    paint(line.slice(-2), true);
  } else if (mode === "arrow") {
    edits.at(-1).arrow[1] = point(e);
    redraw();
  } else if (mode === "move") {
    rect = {...old,x:clamp(old.x+a-x,0,frameWidth-old.w),y:clamp(old.y+b-y,0,frameHeight-old.h)};
  } else {
    rect = {x:Math.min(x,a),y:Math.min(y,b),w:Math.abs(x-a),h:Math.abs(y-b)};
    box.hidden = false;
  }
  if ((mode === "move" || mode === "resize") && edits.length) {
    marks.style.width = px(old.w);
    marks.style.height = px(old.h);
    marks.style.transform = "translate(" + px(old.x-rect.x) + "," + px(old.y-rect.y) + ")";
  }
  if (!tool) layout();
};
function resetPreview() {
  marks.style.width = marks.style.height = "";
  marks.style.transform = "";
}
function abortGesture() {
  resetPreview();
  const {mode,old,id} = gesture;
  gesture = null;
  if (mode === "pen" || mode === "arrow" || mode === "redact") edits.pop().element?.remove();
  rect = old;
  if (surface.hasPointerCapture(id)) surface.releasePointerCapture(id);
  if (rect) redraw();
  layout();
  leaveTool();
}
surface.onpointercancel = () => { if (gesture) abortGesture(); };
surface.onpointerup = e => {
  if (gesture?.mode === "redact" && e.pointerId === gesture.id) drawMask(e);
};
surface.onlostpointercapture = e => {
  if (!gesture || gesture.id !== e.pointerId) return;
  resetPreview();
  const {mode,old} = gesture;
  gesture = null;
  if (!rect || rect.w < 4 || rect.h < 4) rect = old;
  if (mode === "arrow") {
    const [a, b] = edits.at(-1).arrow;
    if (Math.hypot(b[0]-a[0], b[1]-a[1]) < 4) edits.pop();
  }
  if (mode === "pen" || mode === "arrow" || mode === "redact") inkEditedLast = true;
  else anchorInk(old,rect);
  if (rect && edits.length && mode !== "redact") redraw();
  tools();
  layout();
  if (rect && !document.body.classList.contains("clear")) promptBox.focus();
};
document.onkeydown = e => {
  if (e.isComposing || e.keyCode === 229) return;
  if (e.key === "F5") {
    e.preventDefault();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "c" &&
      ready && rect && !gesture && !sending && picker.hidden && !openPicker()) {
    const el = document.activeElement;
    const textSelected = (el?.tagName === "TEXTAREA" || el?.tagName === "INPUT") && el.selectionStart !== el.selectionEnd;
    if (!textSelected) {
      e.preventDefault();
      if (!e.repeat) copyCrop();
      return;
    }
  }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase()==="r") {
    e.preventDefault();
    if (!attachTitle) {
      openPicker()?.close();
      if (ready && rect && !e.repeat && !gesture && !sending && !document.body.classList.contains("clear")) routes.resumeLast();
    }
    return;
  }
  if (!ready) {
    if (e.key === "Escape") $("#close").click();
    return;
  }
  if (!gesture && (e.key === "F2" || (e.key === "Escape" && document.body.classList.contains("clear")))) {
    e.preventDefault();
    if (!picker.hidden) routes.close();
    openPicker()?.close();
    return toggleControls();
  }
  if (!attachTitle && rect && !gesture && !form.hidden && !document.body.classList.contains("clear") &&
      (e.ctrlKey || e.metaKey) && ["k","t"].includes(e.key.toLowerCase())) {
    e.preventDefault();
    if (!e.repeat) (e.key.toLowerCase() === "k" ? routes.open : toolPicker.toggle)();
    return;
  }
  if (!picker.hidden) return routes.key(e);
  if (openPicker()) return openPicker().handle(e);
  if (e.key === "Escape") {
    if (e.repeat) return;
    if (gesture) return abortGesture();
    if (voice.handleEscape()) { e.preventDefault(); return; }
    return tool ? leaveTool() : $("#close").click();
  }
  if (gesture) return;
  if (e.key === "Tab" && !document.body.classList.contains("clear")) {
    const focusable = [...document.querySelectorAll("button:enabled,textarea")].filter(el => el.offsetWidth);
    const first = focusable[0], last = focusable.at(-1);
    if ((!e.shiftKey && e.target === last) || (e.shiftKey && e.target === first)) {
      e.preventDefault();
      (e.shiftKey ? last : first).focus();
    }
  }
  if (!rect && !$("#repeat").hidden && e.key.toLowerCase()==="r" && !e.altKey && !document.body.classList.contains("clear")) {
    e.preventDefault(); $("#repeat").click();
  } else if (!rect && e.code === "Space" && !e.target.closest("button")) {
    e.preventDefault(); $("#full").click();
  } else if (e.target === promptBox && e.key === "Enter" && !e.shiftKey) {
    e.preventDefault(); if (!e.repeat) $("#send").click();
  } else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === "z" && !$("#undo").disabled && (inkEditedLast || e.target !== promptBox)) {
    e.preventDefault(); undo();
  }
};
function updateSendState() {
  const hasText = !!promptBox.value.trim();
  $("#send").disabled = sending || (!attachTitle && !hasText);
  if (attachTitle) {
    const verb = hasText ? "Send to " : "Attach to ";
    $("#send").title = verb + attachTitle + " (Enter)";
    $("#send").setAttribute("aria-label", $("#send").title);
  }
}
function selectionPayload() {
  const strokes = edits.filter(edit => edit.line && visibleStroke(edit.line)).map(edit => edit.line);
  const arrows = edits.filter(edit => edit.arrow && visibleStroke(edit.arrow)).map(edit => edit.arrow);
  const redactions = edits.filter(edit => edit.mask).map(edit => clippedMask(edit.mask)).filter(Boolean);
  return {rect:bounds(),strokes,arrows,redactions,scale:sx()};
}
async function copyCrop() {
  if (!ready || !rect || gesture || sending) return;
  const button = $("#copy"), label = $("#copy span"), icon = $("#copy svg");
  try {
    await invoke("copy_crop", {selection:selectionPayload()});
    clearTimeout(copyTimer);
    button.classList.add("copied");
    icon.innerHTML = '<path d="m4 12 5 5L20 6"/>';
    label.textContent = "Copied";
    copyTimer = setTimeout(() => {
      button.classList.remove("copied");
      icon.innerHTML = '<rect x="8" y="8" width="12" height="13" rx="2"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v10a1 1 0 0 0 1 1h1"/>';
      label.textContent = "";
    }, 1300);
    if (!document.body.classList.contains("clear")) promptBox.focus();
  } catch {
    const alert = $("[role=alert]");
    alert.hidden = false;
    alert.textContent = "Couldn’t copy this selection.";
    layout();
  }
}
promptBox.oninput = () => {
  inkEditedLast = false;
  $("[role=alert]").hidden = true;
  updateSendState();
  promptBox.style.height = "auto";
  promptBox.style.height = px(promptBox.scrollHeight);
  resetPromptScrollbar();
  layout();
};
form.onsubmit = e => { e.preventDefault(); submit(); };
async function submit() {
  voice.cancel();
  const message = promptBox.value.trim();
  if (!ready || sending || (!attachTitle && !message) || !rect || gesture) return;
  $("[role=alert]").hidden = true;
  sending = $("#send").disabled = true;
  try {
    const target = attachTitle ? null : {...routes.selection(),model:modelPicker.selection()};
    await invoke("submit", {selection:selectionPayload(),message,target});
  } catch (error) {
    sending = false;
    updateSendState();
    const alert = $("[role=alert]");
    alert.hidden = false;
    alert.textContent = /available model/i.test(String(error)) ? String(error) : /refresh projects/i.test(String(error))
      ? "Choose another destination or refresh projects from the menu."
      : "Couldn’t send the selection. Try again or capture a new area.";
    layout();
  }
}
async function drawScreen(canvas) {
  const draw = buffer => canvas.getContext("2d",{alpha:false}).putImageData(
    new ImageData(new Uint8ClampedArray(buffer),width,height),0,0);
  const webview = window.chrome?.webview;
  if (webview?.releaseBuffer) {
    const drawn = await new Promise(resolve => {
      let expired = false;
      const finish = ok => {
        clearTimeout(timer);
        webview.removeEventListener("sharedbufferreceived",receive);
        resolve(ok);
      };
      const receive = event => {
        const buffer = event.getBuffer();
        try {
          if (!expired) draw(buffer);
          finish(!expired);
        } catch {
          finish(false);
        } finally {
          webview.releaseBuffer(buffer);
        }
      };
      // A late mapping still needs releasing, but must never repaint the fallback.
      const timer = setTimeout(() => {
        expired = true;
        resolve(false);
      },500);
      webview.addEventListener("sharedbufferreceived",receive);
      invoke("share_pixels").then(sent => { if (!sent) finish(false); }, () => finish(false));
    });
    if (drawn) {
      performance.mark("sharedFrame");
      return;
    }
  }
  draw(await invoke("pixels"));
}
async function initialize() {
  let tools,tool,refresh,previous,draft,attach_title;
  ({width,height,tools,tool,refresh,previous,draft,attach_title} = await invoke("metadata"));
  initialDraft = draft || null;
  attachTitle = attach_title || null;
  if (attachTitle) {
    form.classList.add("attach");
    promptBox.placeholder = "Add a note, or press Enter to attach…";
    promptBox.setAttribute("aria-label", "Attach to " + attachTitle);
    $("#route").hidden = false;
    $("#route").textContent = "Attach to " + attachTitle;
    updateSendState();
  } else {
    modelPicker.setMode("capture");
    toolPicker.load(tools,tool);
  }
  const canvas = $("#screen");
  canvas.width = width;
  canvas.height = height;
  await drawScreen(canvas);
  await styled;
  // WebView2 rounds the viewport outward at fractional display scaling.
  const nativeWidth = width / devicePixelRatio, nativeHeight = height / devicePixelRatio;
  const native = Math.abs(nativeWidth-innerWidth) <= 1 && Math.abs(nativeHeight-innerHeight) <= 1;
  frameWidth = native ? nativeWidth : innerWidth;
  frameHeight = native ? nativeHeight : innerHeight;
  if (previous) {
    const [x,y,w,h] = previous;
    $("#repeat").hidden = false;
    $("#repeat").onclick = () => select({x:x/sx(),y:y/sy(),w:w/sx(),h:h/sy()});
  }
  canvas.style.width = px(frameWidth);
  canvas.style.height = px(frameHeight);
  ready = true;
  await voice.ready;
  const screenBounds = canvas.getBoundingClientRect();
  await invoke("reveal", {loaded:true,viewport:[screenBounds.x,screenBounds.y,screenBounds.width,screenBounds.height,devicePixelRatio]});
  if (!attachTitle) {
    modelPicker.start();
    if (refresh) routes.refresh(tools.find(t => t.id === "t3"));
  }
}
initialize().catch(async () => {
  await styled;
  ready = false;
  $("#area").setAttribute("aria-pressed", "false");
  document.querySelectorAll("nav button:not(#close)").forEach(b => b.disabled = true);
  $("#help").textContent = "Couldn’t load this screen. Press Esc and try again.";
  await invoke("reveal", {loaded:false});
});
