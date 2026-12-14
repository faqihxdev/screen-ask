"use strict";
(async () => {
  const [title, body, label, sticky, reply] = await invoke("content");
  const card = $("article"), answer = $("#answer"), expand = $("#expand");
  $("strong").textContent = $("strong").title = title;
  answer.textContent = body;
  if (!reply) answer.title = body;
  if (sticky && /retry/i.test(label)) {
    $(".close").setAttribute("aria-label","Discard selection");
    $(".close").title = "Discard selection";
  }
  $("#action").textContent = label;
  $("#action").hidden = !label;
  $("footer").hidden = !label && !reply;
  $("#copy").hidden = !reply;
  expand.hidden = !reply || (answer.scrollHeight <= answer.clientHeight && !body.includes("\n"));
  let timer, feedback, done = false, expanded = false;
  const close = act => {
    if (done) return;
    done = true;
    clearTimeout(timer);
    invoke("resolve", { act });
  };
  function schedule() {
    clearTimeout(timer);
    if (!sticky && !expanded && !document.hidden && !card.matches(":hover") && !(document.hasFocus() && card.matches(":focus-within"))) {
      const clipped = answer.scrollHeight > answer.clientHeight || $("strong").scrollWidth > $("strong").clientWidth;
      timer = setTimeout(() => close(false), clipped ? 16000 : 9000);
    }
  }
  if (reply) overlayScrollbar(answer);
  function display(open) {
    expanded = open;
    card.classList.toggle("expanded",open);
    expand.setAttribute("aria-expanded",String(open));
    $("#expand span").textContent = open ? "Collapse" : "Expand";
    answer.tabIndex = open ? 0 : -1;
    answer.scrollTop = 0;
    schedule();
  }
  expand.onclick = async () => {
    if (expand.disabled) return;
    expand.disabled = true;
    display(!expanded);
    const height = expanded ? card.offsetHeight + 24 + answer.scrollHeight - answer.clientHeight : 176;
    try {
      await invoke("resize_reply",{height});
    } catch {
      display(false);
      expand.hidden = true;
      answer.title = body;
    } finally {
      expand.disabled = false;
      if (expanded) answer.focus();
      else if (!expand.hidden) expand.focus();
    }
  };
  $("#copy").onclick = async () => {
    let copied = false;
    try {
      await navigator.clipboard.writeText(body);
      copied = true;
    } catch {
      const field = document.createElement("textarea");
      field.value = body;
      document.body.append(field);
      field.select();
      try { copied = document.execCommand("copy"); }
      catch { copied = false; }
      finally { field.remove(); $("#copy").focus(); }
    }
    $("#copy span").textContent = copied ? "Copied" : "Copy failed";
    clearTimeout(feedback);
    feedback = setTimeout(() => $("#copy span").textContent = "Copy",1800);
  };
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
  await invoke("reveal", {loaded:true});
  schedule();
})();
