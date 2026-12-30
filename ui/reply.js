"use strict";

// The reply box that the notification and the Quick answer window share.
function replyBox(grown,changed) {
  const form = $(".reply"), box = $(".reply textarea"), note = $("#note"), send = $("#send");
  let draft = null, height = 0, claiming = false;
  overlayScrollbar(box);
  const busy = () => draft?.phase === "sending" || draft?.phase === "working";

  function update() {
    box.style.height = "auto";
    box.style.height = box.scrollHeight + "px";
    const text = box.value.trim();
    // Unchanged text is sent again, and an empty box checks for the reply again.
    const again = draft?.phase === "failed" && text === (draft.message || "").trim();
    send.disabled = busy() || !(text || again);
    send.querySelector("span").textContent = again ? draft.button : "";
    send.setAttribute("aria-label",busy() ? "Working" : again ? draft.button : "Send reply");
    form.classList.toggle("busy",busy());
    form.classList.toggle("again",again);
    if (height !== form.offsetHeight) {
      height = form.offsetHeight;
      grown();
    }
  }

  function submit() {
    if (send.disabled) return;
    const message = box.value.trim() || null;
    show({phase:message ? "sending" : "working",message,note:""});
    claiming = true;
    changed();
    invoke("reply",{message}).catch(() => {}).then(() => {
      claiming = false;
      changed();
    });
  }

  function show(next) {
    // Until the app has taken the reply, what it reports is older than what the box shows.
    if (claiming) return;
    const from = draft?.phase, sent = busy();
    draft = next;
    form.hidden = !draft;
    if (!draft) return;
    if (draft.phase !== from) box.value = draft.message ?? (sent ? "" : box.value);
    box.readOnly = busy();
    note.textContent = draft.note;
    note.hidden = !draft.note;
    update();
  }

  box.oninput = () => { update(); changed(); };
  box.onkeydown = e => {
    if (e.isComposing || e.keyCode === 229) return;
    if (e.key === "Escape") {
      e.stopPropagation();
      box.blur();
    } else if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      if (!e.repeat) submit();
    }
  };
  form.onsubmit = e => { e.preventDefault(); submit(); };
  $(".field").onmousedown = e => {
    if (e.target.closest("button,textarea,.scroll-thumb")) return;
    e.preventDefault();
    box.focus();
  };

  return {
    show, busy,
    status: () => ({sending:"Sending…",working:"Working…"})[draft?.phase],
    // Text that would be lost if the window closed on its own.
    unsent: () => !form.hidden && !busy() && !!box.value.trim(),
  };
}
