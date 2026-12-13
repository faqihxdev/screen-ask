"use strict";
const surface = $("main"), box = $("#selection"), marks = $("#marks");
const form = $("form"), promptBox = $("textarea"), picker = $("section");
const search = $("input"), list = $("#projects"), destination = $("#project");
const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, hi));
const px = value => value + "px";
let width, height, projects, target = null, active = 0;
let rect, gesture, pen = false, strokes = [], sending = false;
const sx = () => width / innerWidth, sy = () => height / innerHeight;
const whole = () => rect && rect.w === innerWidth && rect.h === innerHeight;
function bounds() {
  const x = Math.round(rect.x * sx()), y = Math.round(rect.y * sy());
  return [x, y, Math.round((rect.x + rect.w) * sx()) - x, Math.round((rect.y + rect.h) * sy()) - y];
}
function layout() {
  if (!rect) return;
  const {x,y,w,h} = rect;
  Object.assign(box.style, { left:px(x), top:px(y), width:px(w), height:px(h) });
  box.classList.toggle("full", whole());
  const [, , rw,rh] = bounds();
  $("#size").value = rw + " × " + rh;
  $("#size").hidden = !gesture || pen || w < 120 || h < 48;
  if (form.hidden) return;
  const fw = form.offsetWidth, fh = form.offsetHeight;
  const left = clamp(x + (w-fw)/2, 12, innerWidth-fw-12);
  const top = y+h+14+fh <= innerHeight-12 ? y+h+14 :
    y-fh-14 >= 82 ? y-fh-14 : innerHeight-fh-20;
  Object.assign(form.style, { left:px(left), top:px(top) });
  const above = top-20, below = innerHeight-top-fh-20, up = above > below;
  picker.style.maxHeight = px(Math.min(344,Math.max(above,below)));
  picker.style.top = up ? "auto" : "calc(100% + 8px)";
  picker.style.bottom = up ? "calc(100% + 8px)" : "auto";
}
function tools() {
  $("#pen").disabled = !rect;
  $("#undo").disabled = !strokes.length;
  for (const [id, state] of [["area",!pen && !whole()],["full",!pen && whole()],["pen",pen]]) {
    $("#"+id).setAttribute("aria-pressed", Boolean(state));
  }
  box.classList.toggle("drawing",pen);
  $("#help").hidden = !!rect;
  box.hidden = form.hidden = !rect;
}
function select(next) {
  rect = next;
  pen = false;
  strokes = [];
  marks.width = 0;
  tools();
  layout();
  if (rect) promptBox.focus();
}
function paint(points) {
  const ctx = marks.getContext("2d");
  ctx.lineCap = ctx.lineJoin = "round";
  ctx.beginPath();
  ctx.moveTo(...points[0]);
  for (const [x,y] of points.slice(1)) ctx.lineTo(x,y);
  if (points.length === 1) ctx.lineTo(points[0][0]+0.01, points[0][1]);
  for (const [color,weight] of [["black",5],["white",3]]) {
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
  strokes.pop();
  redraw();
  tools();
  promptBox.focus();
}
$("#area").onclick = () => select(null);
$("#full").onclick = () => select({x:0,y:0,w:innerWidth,h:innerHeight});
$("#pen").onclick = () => { pen = !pen; tools(); promptBox.focus(); };
$("#undo").onclick = undo;
$("#close").onclick = () => invoke("cancel");
function point(e) {
  return [(e.clientX-rect.x)*sx(), (e.clientY-rect.y)*sy()];
}
surface.onpointerdown = e => {
  if (gesture || e.button !== 0 || !width) return;
  if (!picker.hidden) { closePicker(); return; }
  const inside = box.contains(e.target);
  if (pen && !inside) return;
  if (!pen && whole()) return;
  e.preventDefault();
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
    if (mode === "new") select(null);
    form.hidden = $("#help").hidden = true;
  }
};
surface.onpointermove = e => {
  if (!gesture || e.pointerId !== gesture.id) return;
  const {x,y,old,mode} = gesture;
  const a = clamp(e.clientX,0,innerWidth), b = clamp(e.clientY,0,innerHeight);
  if (mode === "pen") {
    const line = strokes.at(-1);
    const p = point(e);
    if (Math.hypot(p[0]-line.at(-1)[0], p[1]-line.at(-1)[1]) < 1) return;
    line.push(p);
    paint(line.slice(-2));
  } else if (mode === "move") {
    rect = {...old,x:clamp(old.x+a-x,0,innerWidth-old.w),y:clamp(old.y+b-y,0,innerHeight-old.h)};
  } else {
    rect = {x:Math.min(x,a),y:Math.min(y,b),w:Math.abs(x-a),h:Math.abs(y-b)};
    box.hidden = false;
  }
  if (!pen) layout();
};
surface.onlostpointercapture = e => {
  if (!gesture || gesture.id !== e.pointerId) return;
  const {mode,old} = gesture;
  gesture = null;
  if (!rect || rect.w < 4 || rect.h < 4) rect = mode === "resize" ? old : null;
  if (mode === "resize" && strokes.length) {
    for (const line of strokes) for (const p of line) {
      p[0] += (old.x-rect.x)*sx();
      p[1] += (old.y-rect.y)*sy();
    }
  }
  if (rect && strokes.length) redraw();
  tools();
  layout();
  if (rect) promptBox.focus();
};
function closePicker() {
  picker.hidden = true;
  destination.setAttribute("aria-expanded","false");
  promptBox.focus();
}
function highlight(index) {
  if (!list.children.length) return;
  active = (index + list.children.length) % list.children.length;
  list.querySelector(".active")?.classList.remove("active");
  const item = list.children[active];
  item.classList.add("active");
  search.setAttribute("aria-activedescendant", item.id);
  item.scrollIntoView({block:"nearest"});
}
function populate() {
  list.replaceChildren();
  search.removeAttribute("aria-activedescendant");
  let selected = 0;
  for (const p of projects) {
    if (!p.title.toLowerCase().includes(search.value.trim().toLowerCase())) continue;
    const option = document.createElement("div");
    option.id = "option-" + list.children.length;
    option.setAttribute("role","option");
    option.setAttribute("aria-selected",p.id === target);
    option.textContent = p.title;
    if (p.id === target) selected = list.children.length;
    option.onclick = () => {
      target = p.id;
      $("#project span").textContent = destination.title = p.title;
      closePicker();
    };
    option.onpointermove = () => highlight(Number(option.id.slice(7)));
    list.append(option);
  }
  $("section p").hidden = !!list.children.length;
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
  if (!picker.hidden) {
    if (["ArrowDown","ArrowUp","Enter","Escape","Tab"].includes(e.key)) {
      e.preventDefault();
      if (e.key === "Enter") list.children[active]?.click();
      else if (e.key.startsWith("Arrow")) highlight(active + (e.key==="ArrowDown" ? 1 : -1));
      else closePicker();
    }
    return;
  }
  if (e.key === "Escape") return $("#close").click();
  if (gesture) return;
  if (!rect && e.code === "Space" && !e.target.closest("button")) {
    e.preventDefault(); $("#full").click();
  } else if (e.target === promptBox && e.key === "Enter" && !e.shiftKey) {
    e.preventDefault(); if (!e.repeat) $("#send").click();
  } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z" && strokes.length && (!promptBox.value || e.target !== promptBox)) {
    e.preventDefault(); undo();
  }
};
promptBox.oninput = () => {
  $("#send").disabled = !promptBox.value.trim() || sending;
  promptBox.style.height = "auto";
  promptBox.style.height = px(promptBox.scrollHeight);
  layout();
};
form.onsubmit = async e => {
  e.preventDefault();
  const message = promptBox.value.trim();
  if (sending || !message || !rect || gesture) return;
  sending = $("#send").disabled = true;
  try {
    await invoke("submit", {selection:{rect:bounds(),strokes,scale:sx()},message,project:target});
  } catch (error) {
    sending = $("#send").disabled = false;
    const alert = $("[role=alert]");
    alert.hidden = false;
    alert.textContent = String(error);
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
  canvas.getContext("2d",{alpha:false}).putImageData(new ImageData(bytes,width,height),0,0);
  await invoke("reveal", {loaded:true});
}
initialize().catch(async () => {
  $("#help").textContent = "Couldn’t load this screen. Press Esc and try again.";
  await invoke("reveal", {loaded:false});
});
