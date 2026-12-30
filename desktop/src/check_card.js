(() => {
  const expect = (what, ok) => { if (!ok) throw what; };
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
    target({ tool: "t3", project: null, thread: null });

    $("#tool").click();
    expect("menu", $("#toolPicker").offsetHeight > 100 && names("#toolPicker button") === "T3 Code,Claude Code,Gemini CLI");
    expect("menu focus", document.activeElement.textContent === "T3 Code");
    $("#tool").click();
    expect("menu stayed open", $("#toolPicker").hidden && document.activeElement === promptBox);

    use("Claude Code");
    expect("prompt", promptBox.placeholder === "Ask Claude Code about this selection…");
    target({ tool: "claude", project: null, thread: null });
    expect("models", quickPicker.selection().model === "sonnet" && $("#chooseModel").offsetWidth);
    routes.open();
    expect("folders", names("#projects .name") === "Why does this wrap?,Scratch,site,api");
    $("#projects [role=option]").click();
    target({ tool: "claude", project: "code/site", thread: "sample" });
    expect("route", $("#route").textContent === "Reply in site");
    routes.open();
    [...document.querySelectorAll("#projects [role=option]")].at(-1).click();
    target({ tool: "claude", project: "code/api", thread: null });
    expect("folder", $("#project span").textContent === "api");

    use("Gemini CLI");
    target({ tool: "gemini", project: null, thread: null });
    expect("default model", quickPicker.selection().model === "" && !$("#chooseModel").offsetWidth);

    use("T3 Code");
    target({ tool: "t3", project: null, thread: null });
    expect("T3 Code", promptBox.placeholder === "Ask T3 about this selection…" && $("#chooseModel").offsetWidth);
    expect("model label", $("#askOnce").ariaLabel === $("#askOnce").title);
    invoke("checked");
  } catch (error) {
    invoke("checked", { error: String(error) });
  }
})();
