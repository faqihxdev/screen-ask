"use strict";
const surface = $("main"), box = $("#selection"), marks = $("#marks");
const form = $("form"), promptBox = $("textarea"), picker = $("section");
const search = $("input"), list = $("#projects"), destination = $("#project");
const toolbar = $("nav");
const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, hi));
const px = value => value + "px";
let width, height, projects, target = null, active = 0;
let rect, gesture, pen = false, strokes = [], sending = false;
let ready = false, restoreTimer, press;
let lastArea = null, inkEditedLast = false;
let frameWidth, frameHeight;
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
function layout() {
  if (!gesture) positionTools();
  if (!rect) return;
  const {x,y,w,h} = rect;
  Object.assign(box.style, { left:px(x), top:px(y), width:px(w), height:px(h) });
  box.classList.toggle("full", whole());
  box.classList.toggle("tiny", w < 40 || h < 40);
  const [, , rw,rh] = bounds();
  $("#size").value = rw + " × " + rh;
  $("#size").hidden = !gesture || pen || w < 120 || h < 48;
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
  const above = top-toolbarBottom-20;
  const below = innerHeight-top-fh-20, up = above > below;
  picker.style.maxHeight = px(Math.min(344,Math.max(above,below)));
  picker.style.top = up ? "auto" : "calc(100% + 8px)";
  picker.style.bottom = up ? "calc(100% + 8px)" : "auto";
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
function tools() {
  $("#pen").disabled = !rect;
  $("#undo").disabled = !rect || !strokes.some(visibleStroke);
  for (const [id, state] of [["area",!whole()],["full",whole()],["pen",pen]]) {
    $("#"+id).setAttribute("aria-pressed", Boolean(state));
  }
  box.classList.toggle("drawing",pen);
  $("#help").hidden = !!rect;
  box.hidden = form.hidden = !rect;
}
function anchorInk(from, to) {
  const dx = ((from?.x || 0) - (to?.x || 0)) * sx();
  const dy = ((from?.y || 0) - (to?.y || 0)) * sy();
  for (const line of strokes) for (const p of line) {
    p[0] += dx;
    p[1] += dy;
  }
}
function select(next) {
  if (!ready) return;
  anchorInk(rect, next);
  rect = next;
  pen = false;
  marks.width = 0;
  if (rect && strokes.length) redraw();
  tools();
  layout();
  (rect ? promptBox : surface).focus();
}
function paint(points) {
  const ctx = marks.getContext("2d");
  ctx.lineCap = ctx.lineJoin = "round";
  ctx.beginPath();
  ctx.moveTo(...points[0]);
  for (const [x,y] of points.slice(1)) ctx.lineTo(x,y);
  if (points.length === 1) ctx.lineTo(points[0][0]+0.01, points[0][1]);
  for (const [color,weight] of [["black",7],["white",4]]) {
    ctx.strokeStyle = color;
    ctx.lineWidth = weight*sx();
    ctx.stroke();
  }
}
function redraw() {
  const [, ,w,h] = bounds();
  marks.width = w;
  marks.height = h;
  strokes.forEach(paint);
}
function undo() {
  const index = strokes.findLastIndex(visibleStroke);
  if (index < 0) return;
  strokes.splice(index,1);
  redraw();
  tools();
  promptBox.focus();
}
function leavePen() {
  pen = false;
  tools();
  layout();
  (rect ? promptBox : surface).focus();
}
$("#area").onclick = () => whole() ? select(lastArea) : leavePen();
$("#full").onclick = () => {
  if (whole()) return leavePen();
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
$("#pen").onclick = () => {
  if (pen) return leavePen();
  pen = true;
  tools();
  promptBox.focus();
};
$("#undo").onclick = undo;
$("#close").onclick = () => invoke("cancel");
function point(e) {
  return [(e.clientX-rect.x)*sx(), (e.clientY-rect.y)*sy()];
}
surface.onpointerdown = e => {
  if (gesture || e.button !== 0 || !ready) return;
  e.preventDefault();
  $("#restore").hidden = true;
  if (!picker.hidden) { closePicker(); return; }
  const inside = box.contains(e.target);
  if (pen && !inside) return;
  if (!pen && whole()) return;
  surface.setPointerCapture(e.pointerId);
  const edge = e.target.dataset.edge;
  const mode = pen ? "pen" : edge ? "resize" : inside ? "move" : "new";
  gesture = {mode, x:e.clientX, y:e.clientY, old:rect, id:e.pointerId};
  if (edge) {
    gesture.x = rect.x + (edge.endsWith("w") ? rect.w : 0);
    gesture.y = rect.y + (edge.startsWith("n") ? rect.h : 0);
  }
  if (pen) {
    if (!strokes.length) redraw();
    strokes.push([point(e)]);
    paint(strokes.at(-1));
  } else {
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
  if (mode === "pen") {
    const line = strokes.at(-1);
    const p = point(e);
    if (Math.hypot(p[0]-line.at(-1)[0], p[1]-line.at(-1)[1]) < 1) return;
    line.push(p);
    paint(line.slice(-2));
  } else if (mode === "move") {
    rect = {...old,x:clamp(old.x+a-x,0,frameWidth-old.w),y:clamp(old.y+b-y,0,frameHeight-old.h)};
  } else {
    rect = {x:Math.min(x,a),y:Math.min(y,b),w:Math.abs(x-a),h:Math.abs(y-b)};
    box.hidden = false;
  }
  if ((mode === "move" || mode === "resize") && strokes.length) {
    marks.style.width = px(old.w);
    marks.style.height = px(old.h);
    marks.style.transform = "translate(" + px(old.x-rect.x) + "," + px(old.y-rect.y) + ")";
  }
  if (!pen) layout();
};
function resetPreview() {
  marks.style.width = marks.style.height = "";
  marks.style.transform = "";
}
function abortGesture() {
  resetPreview();
  const {mode,old,id} = gesture;
  gesture = null;
  if (mode === "pen") strokes.pop();
  rect = old;
  if (surface.hasPointerCapture(id)) surface.releasePointerCapture(id);
  if (rect) redraw();
  layout();
  leavePen();
}
surface.onpointercancel = () => { if (gesture) abortGesture(); };
surface.onlostpointercapture = e => {
  if (!gesture || gesture.id !== e.pointerId) return;
  resetPreview();
  const {mode,old} = gesture;
  gesture = null;
  if (!rect || rect.w < 4 || rect.h < 4) rect = old;
  if (mode === "pen") inkEditedLast = true;
  if (mode !== "pen") anchorInk(old,rect);
  if (rect && strokes.length) redraw();
  tools();
  layout();
  if (rect && !document.body.classList.contains("clear")) promptBox.focus();
};
function closePicker() {
  picker.hidden = true;
  destination.setAttribute("aria-expanded","false");
  promptBox.focus();
}
function highlight(index, scroll = true) {
  if (!list.children.length) return;
  active = (index + list.children.length) % list.children.length;
  list.querySelector(".active")?.classList.remove("active");
  const item = list.children[active];
  item.classList.add("active");
  search.setAttribute("aria-activedescendant", item.id);
  if (scroll) item.scrollIntoView({block:"nearest"});
}
function scrollHint() {
  list.classList.toggle("more", list.scrollHeight-list.scrollTop > list.clientHeight+1);
}
list.onscroll = scrollHint;
function populate() {
  list.replaceChildren();
  search.removeAttribute("aria-activedescendant");
  let selected = 0;
  for (const p of projects) {
    if (!p.title.toLowerCase().includes(search.value.trim().toLowerCase())) continue;
    const option = document.createElement("div");
    option.id = "option-" + list.children.length;
    option.setAttribute("role","option");
    const isSelected = p.id === target;
    option.setAttribute("aria-selected",isSelected);
    option.textContent = p.title;
    if (isSelected) {
      selected = list.children.length;
      option.insertAdjacentHTML("beforeend", '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m4 12 5 5L20 6"/></svg>');
    }
    option.onclick = () => {
      target = p.id;
      $("#project span").textContent = destination.title = p.title;
      closePicker();
    };
    option.onpointermove = () => highlight(Number(option.id.slice(7)), false);
    list.append(option);
  }
  $("section p").hidden = !!list.children.length;
  scrollHint();
  highlight(selected);
}
destination.onclick = () => {
  if (!picker.hidden) return closePicker();
  search.value = "";
  picker.hidden = false;
  destination.setAttribute("aria-expanded","true");
  populate();
  search.focus();
};
search.oninput = populate;
document.addEventListener("pointerdown", e => {
  if (!picker.hidden && !picker.contains(e.target) && !destination.contains(e.target) && !surface.contains(e.target)) closePicker();
});
document.onkeydown = e => {
  if (e.isComposing || e.keyCode === 229) return;
  if (!ready) {
    if (e.key === "Escape") $("#close").click();
    return;
  }
  if (!gesture && (e.key === "F2" || (e.key === "Escape" && document.body.classList.contains("clear")))) {
    e.preventDefault();
    if (!picker.hidden) closePicker();
    return toggleControls();
  }
  if (!picker.hidden) {
    if (["ArrowDown","ArrowUp","Enter","Escape","Tab"].includes(e.key)) {
      e.preventDefault();
      if (e.key === "Enter") {
        const option = list.children[active];
        if (!option || e.repeat) return;
        const row = option.getBoundingClientRect(), viewport = list.getBoundingClientRect();
        if (row.bottom <= viewport.top || row.top >= viewport.bottom) {
          highlight(active);
        } else option.click();
      }
      else if (e.key.startsWith("Arrow")) highlight(active + (e.key==="ArrowDown" ? 1 : -1));
      else closePicker();
    }
    return;
  }
  if (e.key === "Escape") {
    if (e.repeat) return;
    if (gesture) return abortGesture();
    return pen ? leavePen() : $("#close").click();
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
  if (!rect && e.code === "Space" && !e.target.closest("button")) {
    e.preventDefault(); $("#full").click();
  } else if (e.target === promptBox && e.key === "Enter" && !e.shiftKey) {
    e.preventDefault(); if (!e.repeat) $("#send").click();
  } else if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === "z" && !$("#undo").disabled && (inkEditedLast || e.target !== promptBox)) {
    e.preventDefault(); undo();
  }
};
promptBox.oninput = () => {
  inkEditedLast = false;
  $("[role=alert]").hidden = true;
  $("#send").disabled = !promptBox.value.trim() || sending;
  promptBox.style.height = "auto";
  promptBox.style.height = px(promptBox.scrollHeight);
  layout();
};
form.onsubmit = async e => {
  e.preventDefault();
  const message = promptBox.value.trim();
  if (!ready || sending || !message || !rect || gesture) return;
  $("[role=alert]").hidden = true;
  sending = $("#send").disabled = true;
  try {
    await invoke("submit", {selection:{rect:bounds(),strokes:strokes.filter(visibleStroke),scale:sx()},message,project:target});
  } catch (error) {
    sending = $("#send").disabled = false;
    const alert = $("[role=alert]");
    alert.hidden = false;
    alert.textContent = String(error).includes("Refresh projects")
      ? "Choose another project or refresh projects from the menu."
      : "Couldn’t send the selection. Try again or capture a new area.";
    layout();
  }
};
async function initialize() {
  [width,height,projects] = await invoke("metadata");
  projects.unshift({id:null,title:"Scratch"});
  const canvas = $("#screen");
  canvas.width = width;
  canvas.height = height;
  const bytes = new Uint8ClampedArray(await invoke("pixels"));
  // WebView2 rounds the viewport outward at fractional display scaling.
  const nativeWidth = width / devicePixelRatio, nativeHeight = height / devicePixelRatio;
  const native = Math.abs(nativeWidth-innerWidth) <= 1 && Math.abs(nativeHeight-innerHeight) <= 1;
  frameWidth = native ? nativeWidth : innerWidth;
  frameHeight = native ? nativeHeight : innerHeight;
  canvas.style.width = px(frameWidth);
  canvas.style.height = px(frameHeight);
  canvas.getContext("2d",{alpha:false}).putImageData(new ImageData(bytes,width,height),0,0);
  ready = true;
  const screenBounds = canvas.getBoundingClientRect();
  await invoke("reveal", {loaded:true,viewport:[screenBounds.x,screenBounds.y,screenBounds.width,screenBounds.height,devicePixelRatio]});
}
initialize().catch(async () => {
  ready = false;
  $("#area").setAttribute("aria-pressed", "false");
  document.querySelectorAll("nav button:not(#close)").forEach(b => b.disabled = true);
  $("#help").textContent = "Couldn’t load this screen. Press Esc and try again.";
  await invoke("reveal", {loaded:false});
});
