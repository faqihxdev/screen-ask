"use strict";

function overlayScrollbar(view) {
  const thumb = document.createElement("div");
  thumb.className = "scroll-thumb";
  thumb.setAttribute("aria-hidden","true");
  view.after(thumb);
  let timer, drag, travel, range, last = 0;

  function reset() {
    last = view.scrollTop;
    thumb.hidden = true;
    thumb.classList.remove("visible");
  }

  function show() {
    const height = view.clientHeight;
    range = view.scrollHeight - height;
    const track = height - 4;
    if (range <= 0 || track <= 0) return reset();
    const size = Math.max(Math.min(28,track/2),track*height/view.scrollHeight);
    travel = track - size;
    thumb.style.height = size + "px";
    thumb.style.transform = "translateY(" + (2 + travel*view.scrollTop/range) + "px)";
    thumb.hidden = false;
    thumb.classList.add("visible");
    clearTimeout(timer);
    timer = setTimeout(() => thumb.classList.remove("visible"),1000);
  }

  view.addEventListener("scroll",() => {
    if (last === view.scrollTop) return;
    last = view.scrollTop;
    show();
  });
  thumb.onpointerdown = e => {
    if (e.button !== 0 || !e.isPrimary) return;
    e.preventDefault();
    thumb.setPointerCapture(e.pointerId);
    drag = {y:e.clientY,top:view.scrollTop};
    thumb.classList.add("dragging");
  };
  thumb.onpointermove = e => {
    if (drag && thumb.hasPointerCapture(e.pointerId))
      view.scrollTop = drag.top + (e.clientY-drag.y)*range/travel;
  };
  thumb.onlostpointercapture = () => {
    drag = null;
    thumb.classList.remove("dragging");
    if (!thumb.hidden) show();
  };
  thumb.onwheel = e => {
    if (e.ctrlKey) return;
    e.preventDefault();
    view.scrollTop += e.deltaY * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? view.clientHeight : 1);
  };
  new ResizeObserver(reset).observe(view);
  return reset;
}
