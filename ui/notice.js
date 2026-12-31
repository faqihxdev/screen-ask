"use strict";
(async () => {
  const card = $("article"), heading = $("#title"), text = $("#body"), action = $("#action");
  let current, timer, done = false, version = 0, sizing = styled;

  const close = act => {
    if (done) return;
    done = true;
    clearTimeout(timer);
    invoke("resolve", { act });
  };
  function schedule() {
    clearTimeout(timer);
    if (!current.sticky && !document.hidden && !card.matches(":hover") && !(document.hasFocus() && card.matches(":focus-within"))) {
      const clipped = text.scrollHeight > text.clientHeight || heading.scrollWidth > heading.clientWidth;
      timer = setTimeout(() => close(false), clipped ? 16000 : 9000);
    }
  }
  // The blur behind the card fills the window, so the two must stay the same size.
  function fit() {
    const resized = sizing.then(() => {
      card.classList.add("natural");
      const height = card.offsetHeight + 24;
      card.classList.remove("natural");
      return invoke("resize",{height});
    });
    sizing = resized.catch(() => {});
    return sizing;
  }
  async function refresh() {
    const asked = ++version;
    const next = await invoke("content").catch(() => null);
    if (!next || done || asked !== version) return;
    current = next;
    heading.textContent = heading.title = next.title;
    text.textContent = text.title = next.body;
    action.textContent = next.label;
    action.hidden = !next.label;
    card.classList.toggle("opens",next.opens);
    await fit();
    schedule();
  }
  let latest;
  window.refreshNotice = () => latest = refresh();
  $(".close").onclick = () => close(false);
  action.onclick = () => close(true);
  card.onclick = e => { if (current.opens && !e.target.closest("button")) close(true); };
  document.onkeydown = e => { if (e.key === "Escape" && !e.repeat) close(false); };
  window.refreshNotice();
  // A newer refresh takes over from the first one.
  for (let seen; seen !== latest;) await (seen = latest);
  for (const event of ["mouseenter","mouseleave","focusin","focusout"]) card.addEventListener(event, () => requestAnimationFrame(schedule));
  window.addEventListener("blur",schedule);
  window.addEventListener("focus",schedule);
  document.onvisibilitychange = schedule;
  card.classList.add("fitted");
  await invoke("reveal", {loaded:true});
  schedule();
})();
