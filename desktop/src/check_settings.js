(async () => {
  const expect = (what, ok) => { if (!ok) throw what; };
  const until = async (what, test) => {
    for (const end = Date.now() + 4000; !test();) {
      if (Date.now() > end) throw what;
      await new Promise(done => setTimeout(done, 20));
    }
  };
  try {
    expect("voice group visible", $("#voice").offsetHeight > 60);
    expect("auto listen default on", $("#autoListen").checked === true);
    expect("os speech default", /^Off · Using (Windows|macOS) Speech$/.test($("#voiceKeyState").textContent));
    expect("paste button", $("#voiceKeyEdit").textContent === "Paste" && $("#voiceKeyClear").hidden);

    $("#autoListen").click();
    await until("auto listen off", () => $("#autoListen").checked === false);
    $("#autoListen").click();
    await until("auto listen restored", () => $("#autoListen").checked === true);

    $("#voiceKeyEdit").click();
    expect("key editor opened", !$("#voiceKeyForm").hidden && $("#voiceKeyEdit").textContent === "Cancel");
    $("#voiceKeyInput").value = "bad-key";
    $("#voiceKeyForm").dispatchEvent(new Event("submit", { cancelable: true }));
    await until("bad key rejected", () => !$("#voiceProblem").hidden && /API key/i.test($("#voiceProblem").textContent));

    $("#voiceKeyInput").value = "AIza-smoke-test";
    $("#voiceKeyForm").dispatchEvent(new Event("submit", { cancelable: true }));
    await until("key saved", () => $("#voiceKeyForm").hidden && $("#voiceKeyState").textContent === "Saved · Gemini Live" &&
      $("#voiceKeyEdit").textContent === "Replace" && !$("#voiceKeyClear").hidden);

    $("#voiceKeyClear").click();
    await until("key cleared", () => /^Off · Using (Windows|macOS) Speech$/.test($("#voiceKeyState").textContent) &&
      $("#voiceKeyEdit").textContent === "Paste" && $("#voiceKeyClear").hidden);

    invoke("checked");
  } catch (error) {
    invoke("checked", { error: String(error) });
  }
})();
