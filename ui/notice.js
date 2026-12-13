"use strict";
(async () => {
  const [title, body, label, sticky] = await invoke("content");
  $("strong").textContent = $("strong").title = title;
  $("p").textContent = $("p").title = body;
  if (sticky && /retry/i.test(label)) {
    $(".close").setAttribute("aria-label","Discard selection");
    $(".close").title = "Discard selection";
  }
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
      const clipped = $("p").scrollHeight > $("p").clientHeight || $("strong").scrollWidth > $("strong").clientWidth;
      timer = setTimeout(() => close(false), clipped ? 16000 : 9000);
    }
  }
  $(".close").onclick = () => close(false);
  $("#action").onclick = () => close(true);
  document.onkeydown = e => { if (e.key === "Escape") close(false); };
  for (const event of ["mouseenter","mouseleave","focusin","focusout"]) $("article").addEventListener(event, () => requestAnimationFrame(schedule));
  document.onvisibilitychange = schedule;
  await invoke("reveal", {loaded:true});
  schedule();
})();
