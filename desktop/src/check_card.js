(async () => {
  const expect = (what, ok) => { if (!ok) throw what; };
  const until = async (what, test) => {
    for (const end = Date.now() + 4000; !test();) {
      if (Date.now() > end) throw what;
      await new Promise(done => setTimeout(done, 20));
    }
  };
  const names = where => [...document.querySelectorAll(where)].map(e => e.textContent).join();
  const use = name => {
    $("#tool").click();
    [...$("#toolPicker").children].find(row => row.textContent === name).click();
  };
  const target = expected => expect(`target ${JSON.stringify(routes.selection())}`,
    JSON.stringify(routes.selection()) === JSON.stringify(expected));
  try {
    select({ x: 40, y: 200, w: 300, h: 160 });
    expect("tool button", $("#tool").offsetWidth > 60 && $("#tool span").textContent === "T3 Code");
    expect("footer", $("footer").scrollWidth <= $("footer").clientWidth);
    expect("mic button", $("#mic").offsetWidth > 0 && $("#mic").getBoundingClientRect().right <= $("#model").getBoundingClientRect().left + 1);
    $("#mic").click();
    await until("capture voice active", () => $("#mic").getAttribute("aria-pressed") === "true" && !$("#voiceMeter").hidden && $("#voiceMeter").children.length === 12);
    expect("footer with voice meter", $("footer").scrollWidth <= $("footer").clientWidth);
    await until("capture voice transcript", () => promptBox.value === "Check build");
    expect("capture voice manual send", !$("#send").disabled && !$(".send-wrap").classList.contains("countdown"));
    $("#mic").click();
    await until("capture voice stopped and finalized", () => $("#mic").getAttribute("aria-pressed") === "false" && $("#voiceMeter").hidden && promptBox.value === "Check build.");
    promptBox.value = "";
    promptBox.oninput();
    expect("arrow tool", $("#arrow").offsetWidth > 0 && $("#copy").offsetWidth > 0);
    $("#arrow").click();
    expect("arrow active", $("#arrow").getAttribute("aria-pressed") === "true");
    $("#arrow").click();
    expect("arrow cleared", $("#arrow").getAttribute("aria-pressed") === "false");
    target({ tool: "t3", project: null, thread: null });
    routes.open();
    expect("current t3 group", names("#projects .group").startsWith("Current in T3") &&
      names("#projects .name").startsWith("ScreenAsk development"));
    routes.close();

    $("#tool").click();
    expect("menu", $("#toolPicker").offsetHeight > 100 && names("#toolPicker button") === "T3 Code,Claude Code,Gemini CLI");
    expect("menu focus", document.activeElement.textContent === "T3 Code");
    $("#tool").click();
    expect("menu stayed open", $("#toolPicker").hidden && document.activeElement === promptBox);

    use("Claude Code");
    expect("prompt", promptBox.placeholder === "Ask Claude Code about this selection…");
    target({ tool: "claude", project: null, thread: null });
    // Claude's names and its default come from this computer.
    const model = expected => expect(`model ${$("#model").title}`, expected.test($("#model").textContent));
    model(/^\S/);
    $("#model").click();
    expect("model focus", document.activeElement.id === "findModel");
    [...$("#models").children].find(row => /^Opus/.test(row.textContent)).click();
    expect("no fast mode", !$("#fast").offsetHeight && $("#levels").offsetHeight);
    $("[data-level=high]").click();
    model(/^Opus.* High$/);
    expect("chosen", JSON.stringify(modelPicker.selection()) === '{"instanceId":"claude","model":"opus","options":{"effort":"high"}}');
    $("#model").click();
    expect("model menu stayed open", $("#modelPicker").hidden && document.activeElement === promptBox);
    routes.open();
    expect("folders", names("#projects .name") === "Why does this wrap?,Scratch,site,api");
    $("#projects [role=option]").click();
    target({ tool: "claude", project: "code/site", thread: "sample" });
    expect("route", $("#route").textContent === "Reply in site");
    expect("a reply keeps its model", modelPicker.selection() === null);
    routes.open();
    [...document.querySelectorAll("#projects [role=option]")].at(-1).click();
    target({ tool: "claude", project: "code/api", thread: null });
    expect("folder", $("#project span").textContent === "api");

    use("Gemini CLI");
    target({ tool: "gemini", project: null, thread: null });
    expect("no models", modelPicker.selection() === null && !$("#model").offsetWidth);

    use("T3 Code");
    target({ tool: "t3", project: null, thread: null });
    expect("T3 Code", promptBox.placeholder === "Ask T3 about this selection…");
    model(/^Opus 5\.5 High$/);
    expect("default", modelPicker.selection() === null && $("#model").title.includes("T3 default"));
    expect("logo", $("#model .logo"));
    invoke("checked");
  } catch (error) {
    invoke("checked", { error: String(error) });
  }
})();
