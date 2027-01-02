async stage => {
  const steps = [], texts = [];
  const watch = () => {
    const step = $(".activity:not([hidden]) span")?.textContent;
    const text = [...document.querySelectorAll(".reply .text")].at(-1)?.textContent.trim();
    if (step && step !== steps.at(-1)) steps.push(step);
    if (text && text !== texts.at(-1)) texts.push(text);
    if (stage === "measure" && !step && /example/.test(text)) invoke("checked");
  };
  new MutationObserver(watch).observe(list, { subtree: true, childList: true, characterData: true, attributes: true });
  if (stage === "measure") return;
  const until = async (what, test) => {
    for (const end = Date.now() + 5000; !test();) {
      if (Date.now() > end) throw `${what} ${JSON.stringify({ steps, texts })}`;
      await new Promise(done => setTimeout(done, 20));
    }
  };
  const expect = (what, ok) => { if (!ok) throw `${what} ${JSON.stringify({ steps, texts })}`; };
  const key = (key, shiftKey = false) =>
    box.dispatchEvent(new KeyboardEvent("keydown", { key, shiftKey, bubbles: true, cancelable: true }));
  const type = text => {
    box.focus();
    document.execCommand("insertText", false, text);
  };
  const last = () => $("section:last-child");
  const idle = () => !$(".activity:not([hidden])");
  try {
    if (stage === "ask") {
      expect("quick ask mode", card.classList.contains("composing") && !form.hidden && document.activeElement === box);
      expect("quick ask controls", $("#toScreen").offsetWidth > 0 && $("#tool").offsetWidth > 0 && $("#mic").offsetWidth > 0);
      expect("quick ask mic left of model", $("#mic").getBoundingClientRect().right <= $("#model").getBoundingClientRect().left + 1);
      await until("quick ask auto-listen active", () => $("#mic").getAttribute("aria-pressed") === "true" && !$("#voiceMeter").hidden && $("#voiceMeter").children.length === 12);
      await until("quick ask interim transcript", () => box.value === "Check build");
      // After 1.2 s silence, Quick Ask calls voice_stop to get the cleaned final transcript, then starts the ring.
      await until("quick ask finalized transcript and ring", () =>
        box.value === "Check build." && $(".send-wrap").classList.contains("countdown") &&
        !$(".send-ring").hidden && $("#mic").getAttribute("aria-pressed") === "false");
      key("Escape");
      expect("esc cancels ring and keeps transcript", !$(".send-wrap").classList.contains("countdown") && $(".send-ring").hidden &&
        $("#mic").getAttribute("aria-pressed") === "false" && card.classList.contains("composing") && box.value === "Check build.");

      // Opening #project while listening prevents the silence timer / auto-send ring from firing.
      box.value = "";
      box.oninput();
      $("#mic").click();
      await until("quick ask mic for picker guard", () => box.value === "Check build");
      $("#project").click();
      await until("quick ask picker fit", () =>
        !$("#picker").hidden && box.getBoundingClientRect().bottom <= $("form > footer").getBoundingClientRect().top + 1);
      expect("quick ask current t3", [...document.querySelectorAll("#projects .group")].some(g => g.textContent === "Current in T3"));
      await new Promise(done => setTimeout(done, 1350));
      expect(`picker blocks auto-send ${JSON.stringify({ value: box.value, countdown: $(".send-wrap").classList.contains("countdown"), composing: card.classList.contains("composing") })}`,
        !$(".send-wrap").classList.contains("countdown") && $(".send-ring").hidden && card.classList.contains("composing"));
      routes.close();
      voice.cancel();

      // Typing immediately cancels voice silently and is never overwritten by a late transcript.
      box.value = "";
      box.oninput();
      $("#mic").click();
      await until("quick ask mic restarted", () => $("#mic").getAttribute("aria-pressed") === "true" && !$("#voiceMeter").hidden);
      key("W");
      expect("typing cancels mic silently", $("#mic").getAttribute("aria-pressed") === "false" && $("#voiceMeter").hidden);
      box.value = "";
      type("What is 2+2?");
      await new Promise(done => setTimeout(done, 200));
      expect(`typed text preserved ${JSON.stringify({ value: box.value, disabled: send.disabled, pressed: $("#mic").getAttribute("aria-pressed") })}`,
        box.value === "What is 2+2?" && !send.disabled);
      key("Enter");
      await until("morphed into chat", () => !card.classList.contains("composing") && /Quick answer: What is 2\+2\?/.test(last()?.textContent || "") && idle());
      expect("morphed url and labels", !location.search && box.getAttribute("aria-label") === "Reply");
      const reload = new KeyboardEvent("keydown", { key: "r", ctrlKey: true, bubbles: true, cancelable: true });
      document.dispatchEvent(reload);
      expect("ctrl+r prevented after morph", reload.defaultPrevented);
      expect("pin visible after morph", $("#pin").offsetWidth > 0 && $("#attachCapture").offsetWidth > 0);
      $("#pin").click();
      await until("pinned", () => $("#pin").getAttribute("aria-pressed") === "true");
      $("#pin").click();
      await until("unpinned", () => $("#pin").getAttribute("aria-pressed") === "false");
      return invoke("checked");
    }
    expect("header", $("#title").offsetWidth && $("#place").textContent === "Synthetic · Scratch");
    expect("focus", document.activeElement === box);
    expect("pin and attach", $("#pin").offsetWidth > 0 && $("#attachCapture").offsetWidth > 0);
    if (stage === "reopened") {
      expect("reply while closed", /Echo: Closing/.test(last().textContent) && idle());
      expect("draft", box.value === "Unsent" && !send.disabled);
      return invoke("checked");
    }
    await until("reply", () => idle() && $(".reply:last-child pre button"));
    expect("steps", ["Reading plan.md", "Running tests"].every(step => steps.includes(step)));
    expect("streaming", texts.includes("**90 min") && texts.findIndex(text => /90 minutes[^]*exam$/.test(text)) > 0);
    const who = [...document.querySelectorAll("section")].map(row => row.className).join();
    expect("history", who === "asked,reply,asked,reply" && $("td") && $("#cut").offsetHeight);
    await until("thumbnail", () => $(".gone") && $("canvas")?.width === 80);
    expect("copy", last().querySelector(".copy").offsetHeight);

    expect("model", $("#model").textContent === "Current model");
    $("#model").click();
    await until("models", () => $("[data-model*=astra]"));
    $("[data-model*=astra]").click();
    $("[data-level=high]").click();
    $("#fast").click();
    document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect("model menu", $("#modelPicker").hidden && document.activeElement === box);
    expect("chosen model", $("#model").textContent === "6.3 Astra High" && $("#model .bolt"));

    expect("empty box", !form.hidden && box.placeholder === "Reply" && send.disabled);
    expect("chat mic button", $("#mic").offsetWidth > 0 && $("#mic").getBoundingClientRect().right <= $("#model").getBoundingClientRect().left + 1);
    $("#mic").click();
    await until("chat voice active", () => $("#mic").getAttribute("aria-pressed") === "true" && !$("#voiceMeter").hidden && $("#voiceMeter").children.length === 12);
    await until("chat voice transcript", () => box.value === "Check build");
    expect("chat voice manual send", !send.disabled && !$(".send-wrap").classList.contains("countdown"));
    // Click #mic off (voice_stop) and immediately edit: late final transcript must not overwrite the edit.
    $("#mic").click();
    expect("chat voice stopped visually", $("#mic").getAttribute("aria-pressed") === "false" && $("#voiceMeter").hidden);
    box.selectionStart = box.selectionEnd = box.value.length;
    type(" now");
    await new Promise(done => setTimeout(done, 150));
    expect(`post-stop edit preserved ${JSON.stringify({ value: box.value })}`, box.value === "Check build now");
    box.value = "";
    box.oninput();
    type("And by train?");
    const height = box.offsetHeight;
    expect("Shift+Enter", key("Enter", true));
    document.execCommand("insertText", false, "\nWith bags\nOn a Sunday");
    expect("box did not grow", box.offsetHeight >= height + 38);
    expect("pinned", list.scrollHeight - list.scrollTop - list.clientHeight < 40);
    key("Enter");
    await until("failure", () => last().className === "asked" && last().querySelector(".note button").offsetHeight);
    expect("retry", /Couldn’t send/.test(last().textContent) && !box.value);
    last().querySelector(".note button").click();
    await until("second reply", () => idle() && /Echo: And by train\?/.test(last().textContent));
    expect("model kept", $("#model").textContent === "6.3 Astra High" && $("#model .bolt"));
    expect("question twice", document.querySelectorAll(".asked").length === 3);

    type("Closing");
    key("Enter");
    await until("third turn", () => !idle());
    type("Unsent");
    key("Escape");
  } catch (error) {
    invoke("checked", { error: String(error) });
  }
}
