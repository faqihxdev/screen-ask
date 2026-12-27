"use strict";
(async () => {
  const {title, body, label, sticky, html} = await invoke("content");
  const reply = html != null;
  const card = $("article"), answer = $("#answer"), expand = $("#expand");
  const heading = $("#title");
  heading.textContent = heading.title = title;
  if (reply) {
    answer.classList.add("markdown");
    renderMarkdown(answer,html);
  } else {
    answer.textContent = answer.title = body;
  }
  if (sticky && /retry/i.test(label)) {
    $(".close").setAttribute("aria-label","Discard selection");
    $(".close").title = "Discard selection";
  }
  $("#action").textContent = label;
  $("#action").hidden = !label;
  $("footer").hidden = !label && !reply;
  $("#copy").hidden = !reply;
  expand.hidden = !reply || (answer.scrollHeight <= answer.clientHeight && !body.includes("\n") &&
    !answer.querySelector("pre,table"));
  function linkFocus(open) {
    for (const link of answer.querySelectorAll("a")) link.tabIndex = open || expand.hidden ? 0 : -1;
  }
  linkFocus(false);
  let timer, done = false, expanded = false;
  const close = act => {
    if (done) return;
    done = true;
    clearTimeout(timer);
    invoke("resolve", { act });
  };
  function schedule() {
    clearTimeout(timer);
    if (!sticky && !expanded && !document.hidden && !card.matches(":hover") && !(document.hasFocus() && card.matches(":focus-within"))) {
      const clipped = answer.scrollHeight > answer.clientHeight || heading.scrollWidth > heading.clientWidth;
      timer = setTimeout(() => close(false), clipped ? 16000 : 9000);
    }
  }
  const resetScrollbar = reply && overlayScrollbar(answer);
  function display(open) {
    expanded = open;
    card.classList.toggle("expanded",open);
    expand.setAttribute("aria-expanded",String(open));
    $("#expand span").textContent = open ? "Collapse" : "Expand";
    answer.tabIndex = open ? 0 : -1;
    linkFocus(open);
    answer.scrollTop = 0;
    resetScrollbar();
    schedule();
  }
  const collapsed = card.offsetHeight + 24;
  expand.onclick = async () => {
    if (expand.disabled) return;
    expand.disabled = true;
    display(!expanded);
    const height = expanded ? card.offsetHeight + 24 + answer.scrollHeight - answer.clientHeight : collapsed;
    try {
      await invoke("resize",{height});
    } catch {
      display(!expanded);
      if (!expanded) {
        expand.hidden = true;
        answer.title = body;
      }
    } finally {
      expand.disabled = false;
      if (expanded) answer.focus();
      else if (!expand.hidden) expand.focus();
    }
  };
  if (reply) {
    $("#copy").title = "Copy full answer as Markdown";
    copyFeedback($("#copy"),body);
  }
  $(".close").onclick = () => close(false);
  $("#action").onclick = () => close(true);
  document.onkeydown = e => {
    if (e.key === "Escape" && !e.repeat) {
      if (expanded) expand.click();
      else close(false);
    }
  };
  for (const event of ["mouseenter","mouseleave","focusin","focusout"]) card.addEventListener(event, () => requestAnimationFrame(schedule));
  window.addEventListener("blur",schedule);
  window.addEventListener("focus",schedule);
  document.onvisibilitychange = schedule;
  // The blur behind the card fills the window, so the two must stay the same size.
  await invoke("resize",{height:collapsed}).catch(() => {});
  card.style.top = "12px";
  await invoke("reveal", {loaded:true});
  schedule();
})();
