"use strict";
(async () => {
  const [title, body, label, sticky] = await invoke("content");
  $("strong").textContent = title;
  $("p").textContent = body;
  $("#action").textContent = label;
  $("#action").hidden = !label;
  let timer, done = false;
  const close = act => {
    if (done) return;
    done = true;
    clearTimeout(timer);
    invoke("resolve", { act });
  };
  function schedule() {
    clearTimeout(timer);
    if (!sticky && !document.hidden && !$("article").matches(":hover, :focus-within")) {
      timer = setTimeout(() => close(false), 9000);
    }
  }
  $(".close").onclick = () => close(false);
  $("#action").onclick = () => close(true);
  document.onkeydown = e => { if (e.key === "Escape") close(false); };
  for (const event of ["mouseenter","mouseleave","focusin","focusout"]) $("article").addEventListener(event, schedule);
  document.onvisibilitychange = schedule;
  await invoke("reveal", {loaded:true});
  schedule();
})();
