"use strict";
const toolPicker = (() => {
  const button = $("#tool"), panel = $("#toolPicker");
  const visible = () => !panel.hidden;

  function use(tool) {
    routes.use(tool);
    modelPicker.use(tool);
    $("textarea").placeholder = "Ask " + (tool.models ? tool.name : "T3") +
      (window.ASK_MODE ? " anything…" : " about this selection…");
    $("textarea").setAttribute("aria-label","Ask " + tool.name);
    $("#send").setAttribute("aria-label","Send to " + tool.name + " (Enter)");
    $("#tool span").textContent = tool.name;
    button.title = tool.name + " · Choose tool (Ctrl or ⌘ T)";
    button.setAttribute("aria-label",button.title);
    for (const row of panel.children) row.setAttribute("aria-checked",row.dataset.tool === tool.id);
    $("form [role=alert]").hidden = true;
  }

  function load(tools,first) {
    button.hidden = tools.length < 2;
    button.form.classList.toggle("wide",!button.hidden);
    panel.replaceChildren(...tools.map(tool => {
      const row = document.createElement("button"), name = document.createElement("span");
      row.type = "button";
      row.dataset.tool = tool.id;
      row.setAttribute("role","menuitemradio");
      name.textContent = tool.name;
      row.append(name);
      row.insertAdjacentHTML("beforeend",'<svg viewBox="0 0 24 24" aria-hidden="true"><path d="m4 12 5 5L20 6"/></svg>');
      row.onclick = () => { use(tool); close(); layout(); };
      return row;
    }));
    use(tools.find(tool => tool.id === first));
  }

  function close() {
    panel.hidden = true;
    button.setAttribute("aria-expanded","false");
    window.onPickerToggle?.();
    $("textarea").focus();
  }

  function toggle() {
    if (button.hidden) return;
    if (visible()) return close();
    if (!$("#picker").hidden) routes.close();
    openPicker()?.close();
    panel.hidden = false;
    button.setAttribute("aria-expanded","true");
    window.onPickerToggle?.();
    panel.querySelector("[aria-checked=true]").focus();
  }

  function handle(e) {
    if (["Escape","Tab"].includes(e.key)) {
      e.preventDefault();
      if (!e.repeat) close();
    } else if (["ArrowDown","ArrowUp"].includes(e.key)) {
      e.preventDefault();
      const rows = [...panel.children];
      const step = e.key === "ArrowDown" ? 1 : -1;
      rows[(rows.indexOf(document.activeElement) + step + rows.length) % rows.length].focus();
    }
  }

  button.onclick = toggle;
  document.addEventListener("pointerdown",e => {
    if (visible() && !panel.contains(e.target) && !button.contains(e.target) && !$("main")?.contains(e.target)) close();
  });
  return {load,toggle,close,visible,handle};
})();
