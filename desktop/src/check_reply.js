async height => {
  const form = $(".reply"), box = $(".reply textarea"), send = $("#send");
  const until = async (what, test) => {
    for (const end = Date.now() + 5000; !test();) {
      if (Date.now() > end) throw what;
      await new Promise(done => setTimeout(done, 20));
    }
  };
  const key = (key, shiftKey = false) =>
    box.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey, bubbles: true, cancelable: true }));
  const expect = (what, ok) => { if (!ok) throw what; };
  try {
    expect("missing", form.offsetHeight > 30 && box.offsetWidth > 200 && !box.readOnly);
    expect("placeholder", box.placeholder === "Reply" && send.disabled);
    // The page can still have the size from before the last resize.
    await until("window size", () => Math.abs(innerHeight - height) <= 1);
    const bottom = () => innerHeight - form.getBoundingClientRect().bottom;
    const gap = bottom();
    box.focus();
    document.execCommand("insertText", false, "And by train?");
    expect("typing", box.value === "And by train?" && !send.disabled);
    expect("Shift+Enter", key("Enter", true));
    document.execCommand("insertText", false, "\nWith bags\nOn a Sunday");
    await until("window did not grow", () => innerHeight >= height + 38);
    await until("box left the window", () => Math.abs(bottom() - gap) <= 1);
    key("Escape");
    expect("Esc", document.activeElement !== box && box.value);
    key("Enter");
    await until("sending state", () => box.readOnly);
    await until("failure", () => !box.readOnly && $("#note").offsetHeight && send.textContent.trim() === "Retry");
    expect("draft lost", box.value === "And by train?\nWith bags\nOn a Sunday");
    send.click();
    await until("reply", () => /Echo: And by train\?/.test($(".markdown").textContent));
    await until("empty box", () => !box.readOnly && !box.value && !$("#note").offsetHeight && send.disabled);
    invoke("checked");
  } catch (error) {
    invoke("checked", { error: String(error) });
  }
}
