// Records demo.webp: the real pages in ui/ on the made-up desktop in demo.html, cut together by demo.json.
// Setup once: as for render.mjs, plus Rust and the readme-demo tool in ~/.agents/tools
// Run: node docs/images/demo.mjs [scratch folder] [--render]   (--render reuses the last recording)
import { chromium } from "playwright-core";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const args = process.argv.slice(2);
const scratch = args.find((arg) => !arg.startsWith("--")) ?? join(tmpdir(), "screenask-demo");
const tool = join(homedir(), ".agents", "tools", "readme-demo");
const here = (name) => fileURLToPath(new URL(name, import.meta.url));
const SITE = "http://demo.test/";

async function record() {
  const { prepare } = await import(pathToFileURL(join(tool, "capture.mjs")));
  // The same browser setup as render.mjs, so the glass looks right.
  const browser = await chromium.launch({
    channel: "chromium",
    headless: true,
    args: ["--ignore-gpu-blocklist", "--enable-gpu", ...(process.platform === "win32" ? ["--use-angle=d3d11"] : [])],
  });
  try {
    const page = await browser.newPage({ viewport: { width: 1360, height: 700 }, deviceScaleFactor: 2 });
    page.on("pageerror", (error) => console.error(error));
    let frame;
    await page.route(SITE + "**", (route) => {
      const path = new URL(route.request().url()).pathname.slice(1);
      if (path === "frame.png") return route.fulfill({ body: frame, contentType: "image/png" });
      return route.fulfill({ path: here(path.startsWith("ui/") ? `../../${path}` : "demo.html") });
    });
    const { scene } = await prepare(page, { slow: 10 });
    await page.addInitScript(() => {
      if (window === top) return;
      window.__TAURI__ = {
        window: { getCurrentWindow: () => ({ startDragging() {}, startResizeDragging() {} }) },
        core: { invoke: async (command, args) => top.app[command]?.(args) },
      };
      // The caret blinks on the real clock, which the recording would speed up.
      addEventListener("DOMContentLoaded", () => {
        const style = document.createElement("style");
        style.textContent = "textarea,input { caret-animation:manual }";
        document.head.append(style);
      });
    });
    await page.goto(SITE);
    frame = await page.screenshot();
    await page.evaluate(() => app.load("overlay", "ui/index.html"));
    await page.waitForFunction(() => app.overlayReady);

    const card = page.frameLocator("#overlay iframe");
    const summary = await page.locator("#summary").boundingBox();
    const total = await page.locator("#total").boundingBox();
    const shot = (name, run) => scene(join(scratch, name), run);

    await shot("spot", async ({ move, wait }) => {
      await wait(0.3);
      await move([total.x + 40, total.y + 50], 0.6);
      await wait(0.3);
    });

    await shot("select", async ({ page, move, wait, time }) => {
      const from = [summary.x - 12, summary.y - 12], to = [summary.x + summary.width + 12, summary.y + summary.height + 10];
      await page.evaluate(() => document.querySelector("#overlay").classList.add("shown"));
      await wait(0.3);
      await move(from, 0.5);
      await page.mouse.down();
      // The drawn pointer glides on its own easing, so the drag follows the same curve.
      const start = time(), over = 0.8;
      const glide = move(to, over);
      for (let k = 0; k < 1; await wait(1 / 60)) {
        k = Math.min(1, (time() - start) / over);
        const eased = k * k * k * (k * (k * 6 - 15) + 10);
        await page.mouse.move(...from.map((v, i) => v + (to[i] - v) * eased));
      }
      await glide;
      await page.mouse.up();
      await wait(0.3);
    });

    await shot("circle", async ({ page, move, click, wait }) => {
      await click(card.locator("#pen"), 0.55);
      const x = total.x + total.width / 2, y = total.y + total.height / 2;
      const at = (turn) => [x + 68 * Math.cos(turn) * (1 + turn * 0.004), y + 24 * Math.sin(turn) + turn * 0.3];
      await move(at(-2.4), 0.5);
      await page.mouse.down();
      for (let turn = -2.4; turn < 4.2; turn += 0.24) await move(at(turn), 0.024);
      await page.mouse.up();
      await wait(0.25);
    });

    await shot("agent", async ({ page, click, wait }) => {
      await click(card.locator("#tool"), 0.55);
      await wait(0.2);
      await click(card.locator('[data-tool="claude"]'), 0.4);
      await wait(0.1);
      await click(card.locator("#project"), 0.35);
      await wait(0.2);
      await click(card.locator("[role=option]", { hasText: "Last used" }), 0.4);
      await wait(0.1);
      await click(card.locator("#model"), 0.45);
      await wait(0.1);
      await click(card.locator("#models button", { hasText: "Opus" }), 0.4);
      await wait(0.15);
      await click(card.locator("[data-level=high]"), 0.35);
      await wait(0.2);
      await page.keyboard.press("Escape");
      await wait(0.25);
    });

    await shot("question", async ({ page, move, type, wait }) => {
      const away = move([930, 640], 0.5);
      await type("Why does the discount make the total go up?", 28);
      await away;
      await wait(0.2);
      await page.keyboard.press("Enter");
      await page.waitForFunction(() => app.chatReady);
      await wait(0.15);
    });

    await shot("reply", async ({ page, wait }) => {
      await wait(0.2);
      await page.evaluate(() => app.explain());
      await wait(0.9);
    });

    await shot("follow-up", async ({ page, type, wait }) => {
      await wait(0.1);
      await type("Fix it", 14);
      await wait(0.2);
      await page.keyboard.press("Enter");
      await wait(0.15);
      await page.evaluate(() => app.fix());
      await wait(1.5);
    });
  } finally {
    await browser.close();
  }
}

mkdirSync(scratch, { recursive: true });
if (!args.includes("--render")) await record();
copyFileSync(here("demo.json"), join(scratch, "demo.json"));
const run = (...rest) =>
  execFileSync("cargo", ["run", "-qr", "--manifest-path", join(tool, "Cargo.toml"), "--", ...rest], { cwd: scratch, stdio: "inherit" });
run("render", "demo.json", "-o", here("demo.webp"), "--frames", "composed");
run("check", here("demo.webp"), "--against", "composed", "--sheet", "sheet.png");
