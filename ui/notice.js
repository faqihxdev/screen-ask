"use strict";
(async () => {
  const card = $("article"), answer = $("#answer"), expand = $("#expand");
  const heading = $("#title"), action = $("#action"), copy = $("#copy");
  const resetScrollbar = overlayScrollbar(answer);
  const reply = replyBox(() => fit().catch(() => {}),() => refresh());
  let current, timer, done = false, expanded = false, version = 0, sizing = Promise.resolve();

  function linkFocus() {
    for (const link of answer.querySelectorAll("a")) link.tabIndex = expanded || expand.hidden ? 0 : -1;
  }
  const close = act => {
    if (done) return;
    done = true;
    clearTimeout(timer);
    invoke("resolve", { act });
  };
  function schedule() {
    clearTimeout(timer);
    const waiting = reply.busy() && !current.queued;
    if (!current.sticky && !expanded && !waiting && !reply.unsent() && !document.hidden && !card.matches(":hover") && !(document.hasFocus() && card.matches(":focus-within"))) {
      const clipped = answer.scrollHeight > answer.clientHeight || heading.scrollWidth > heading.clientWidth;
      timer = setTimeout(() => close(false), clipped ? 16000 : 9000);
    }
  }
  function display(open) {
    expanded = open;
    card.classList.toggle("expanded",open);
    expand.setAttribute("aria-expanded",String(open));
    $("#expand span").textContent = open ? "Collapse" : "Expand";
    answer.tabIndex = open ? 0 : -1;
    linkFocus();
    answer.scrollTop = 0;
    resetScrollbar();
    schedule();
  }
  // The blur behind the card fills the window, so the two must stay the same size.
  function fit() {
    const resized = sizing.then(() => {
      const top = answer.scrollTop;
      card.classList.add("natural");
      const height = card.offsetHeight + 24;
      card.classList.remove("natural");
      answer.scrollTop = top;
      return invoke("resize",{height});
    });
    sizing = resized.catch(() => {});
    return resized;
  }
  function render() {
    const {body, html} = current;
    const rich = html != null;
    card.classList.remove("expanded");
    answer.classList.toggle("markdown",rich);
    if (rich) renderMarkdown(answer,html);
    else answer.textContent = body;
    answer.title = rich ? "" : body;
    copy.hidden = !rich;
    expand.hidden = !rich || (answer.scrollHeight <= answer.clientHeight && !body.includes("\n") &&
      !answer.querySelector("pre,table"));
    display(expanded && !expand.hidden);
  }
  async function refresh() {
    const asked = ++version;
    const next = await invoke("content").catch(() => null);
    if (!next || done || asked !== version) return;
    const last = current;
    current = next;
    const {title, body, label, sticky, html, draft} = next;
    if (sticky && /retry/i.test(label)) {
      $(".close").setAttribute("aria-label","Discard selection");
      $(".close").title = "Discard selection";
    }
    action.textContent = label;
    action.hidden = !label;
    action.classList.toggle("primary",!draft);
    $("footer").hidden = !label && html == null;
    if (body !== last?.body || html !== last?.html) render();
    // A notification that opened because of a failed reply already says so.
    const told = draft?.note === `${title}. ${body}`;
    reply.show(told ? {...draft,note:""} : draft);
    const text = reply.status() || title;
    if (heading.textContent !== text) heading.textContent = heading.title = text;
    await fit().catch(() => {});
    schedule();
  }
  window.refreshNotice = refresh;
  expand.onclick = async () => {
    if (expand.disabled) return;
    expand.disabled = true;
    display(!expanded);
    try {
      await fit();
    } catch {
      display(!expanded);
      if (!expanded) {
        expand.hidden = true;
        answer.title = current.body;
      }
    } finally {
      expand.disabled = false;
      if (expanded) answer.focus();
      else if (!expand.hidden) expand.focus();
    }
  };
  copy.title = "Copy full answer as Markdown";
  copyFeedback(copy,() => current.body);
  $(".close").onclick = () => close(false);
  action.onclick = () => close(true);
  document.onkeydown = e => {
    if (e.key === "Escape" && !e.repeat) {
      if (expanded) expand.click();
      else close(false);
    }
  };
  await refresh();
  for (const event of ["mouseenter","mouseleave","focusin","focusout"]) card.addEventListener(event, () => requestAnimationFrame(schedule));
  window.addEventListener("blur",schedule);
  window.addEventListener("focus",schedule);
  document.onvisibilitychange = schedule;
  card.classList.add("fitted");
  await invoke("reveal", {loaded:true});
  schedule();
})();
