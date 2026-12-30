"use strict";

function renderMarkdown(content,html) {
  // Only the native Markdown renderer supplies HTML. The raw reply is for copying.
  content.innerHTML = html;
  for (const link of content.querySelectorAll("a")) {
    const url = link.href;
    link.removeAttribute("href");
    link.setAttribute("role","link");
    link.tabIndex = 0;
    link.title = url;
    link.onclick = () => invoke("open_link",{url});
    link.onkeydown = e => { if (e.key === "Enter" && !e.repeat) link.click(); };
  }
  for (const code of content.querySelectorAll("pre > code")) {
    const copy = document.createElement("button");
    copy.textContent = "Copy code";
    copyFeedback(copy,() => code.textContent);
    code.before(copy);
  }
}
