// Optional UI verification. It uses only the built HTML and an isolated local page.
const { chromium } = require("playwright");
const fs = require("node:fs");
const path = require("node:path");
const assert = require("node:assert/strict");
const html = fs.readFileSync(path.resolve(__dirname, "cfar-explorer.html"), "utf8");
async function main() {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || "/usr/bin/chromium",
    headless: true,
    args: ["--no-sandbox"],
  });
  const errors = [];
  try {
    const page = await browser.newPage({ viewport: { width: 1360, height: 950 } });
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("request", (req) => {
      if (!req.url().startsWith("blob:")) errors.push(req.url());
    });
    await page.setContent(html);
    const checks = await page.evaluate(() => {
      const id = (k) => document.getElementById(k);
      const records = JSON.parse(id("records").textContent);
      const totals = { pairs: 0, endpointRows: 0, controls: 0 };
      const check = (ok, m) => {
        if (!ok) throw new Error(m);
      };
      const change = (k, val) => {
        id(k).value = val;
        id(k).dispatchEvent(new Event("change"));
      };
      const traverse = () => {
        for (const item of id("list").children) {
          item.click();
          const text = id("detail").textContent;
          check(
            !/(NaN|undefined|Infinity|\[object Object\])/.test(text),
            "missing evidence " + text.slice(0, 90),
          );
          check(id("detail").querySelectorAll("svg circle").length > 0, "missing plot");
          const plotted = id("detail").querySelector("svg").innerHTML;
          check(!/NaN|Infinity/.test(plotted), "bad coordinate");
          check(item.getAttribute("aria-pressed") === "true", "inactive item");
          if (id("detail").querySelector(".diagnostic")) totals.controls++;
        }
      };
      for (const letter of ["A", "B", "C", "D"]) {
        const d = records[letter];
        document.querySelector('[data-key="' + letter + '"]').click();
        id("pairs").click();
        check(id("list").children.length === d.pairs.length, "pair count");
        totals.pairs += d.pairs.length;
        traverse();
        change("filter", "tie");
        check(id("list").children.length === d.ties.n, "tie count");
        change("filter", "wrong");
        check(id("list").children.length === { A: 1, B: 0, C: 0, D: 1 }[letter], "wrong decisions");
        change("filter", "miss");
        check(id("list").children.length === d.all.n - d.all.interval_hits, "interval count");
        change("filter", "ABSTAIN");
        check(id("list").children.length === d.all.abstained, "abstention count");
        id("walls").click();
        for (const axis of ["wall1", "wall2", "wall4", "scale2", "scale4"]) {
          change("filter", "");
          change("axis", axis);
          check(id("list").children.length === Object.keys(d.arms).length, "arm count");
          totals.endpointRows += Object.keys(d.arms).length;
          traverse();
          change("filter", "miss");
          const x = d.overall[axis].interval;
          check(id("list").children.length === x.n - x.hits, "wall interval count");
        }
      }
      return totals;
    });
    assert.deepEqual(checks, { pairs: 354, endpointRows: 925, controls: 19 });
    await page.click("#pairs");
    await page.selectOption("#filter", "wrong");
    await page.selectOption("#axis", "2");
    assert.match(await page.locator("#detail").textContent(), /parcel.*Wrong STOP/s);
    await page.click(".diagnostic summary");
    assert.match(await page.locator(".diagnostic").textContent(), /14\.27/);
    const job = page.waitForEvent("download");
    await page.click("#download");
    const file = await job;
    const csv = fs
      .readFileSync(await file.path(), "utf8")
      .trim()
      .split("\r\n");
    assert.equal(csv.length, 2);
    assert.match(csv[1], /parcel\/plain.*parcel\/space/);
    await page.fill("#search", "absent!");
    assert.equal(await page.locator("#download").isDisabled(), true);
    await page.click("#clear");
    await page.click("#more summary");
    for (const width of [1440, 1000, 799, 562, 390, 320]) {
      await page.setViewportSize({ width, height: 920 });
      for (const view of ["pairs", "walls"]) {
        await page.click("#" + view);
        const result = await page.evaluate(() => ({
          viewport: innerWidth,
          doc: document.documentElement.scrollWidth,
          details: document.querySelector("#detail").clientWidth,
        }));
        assert.ok(
          result.doc <= result.viewport + 1 && result.details > 230,
          JSON.stringify(result),
        );
      }
    }
    assert.deepEqual(errors, []);
    console.log(checks, "all filter, export, responsive and offline checks passed");
  } finally {
    await browser.close();
  }
}
main().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
