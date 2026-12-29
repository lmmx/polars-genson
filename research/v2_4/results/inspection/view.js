"use strict";
const $ = (id) => document.getElementById(id);
const data = JSON.parse($("records").textContent);
const esc = (s) =>
  String(s).replace(
    /[&<>"]/g,
    (x) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[x],
  );
const n = (x, d = 2) =>
  Number(x).toLocaleString("en-US", { minimumFractionDigits: d, maximumFractionDigits: d });
const pct = (x, d = 2) => (x > 0 ? "+" : "") + n(x, d) + "%";
const v = (s) => (s === "v23" ? "2.3 local" : s.substring(1).split("").join("."));
const capital = (s) => s.charAt(0).toUpperCase() + s.slice(1);
const tie = (x) => Math.abs(x) <= 5 + 1e-10;
const miss = (c) => c.actual < c.interval[0] || c.actual > c.interval[1];
const wrong = (c) =>
  c.decision !== "ABSTAIN" && (tie(c.actual) || (c.decision === "STOP") !== c.actual > 0);
const median = (numbers) => {
  const a = numbers.slice().sort((x, y) => x - y);
  return (a[Math.floor((a.length - 1) / 2)] + a[Math.floor(a.length / 2)]) / 2;
};
const metrics = {
  wall1: "Wall 1T",
  wall2: "Wall 2T",
  wall4: "Wall 4T",
  scale2: "Scale 2T",
  scale4: "Scale 4T",
};
const gates = {
  scale2: "2T scaling",
  scale4: "4T scaling",
  wall1: "1T wall",
  wall4: "4T wall",
  ordering: "decision direction",
  coverage: "decision coverage",
  ties: "near ties",
  magnitude: "paired magnitude",
  parity: "parity",
};
const descriptions = {
  A: "Structural merge work and ordered fork groups. Inspect the incorrect 4T ledger decision.",
  B: "Sixteen sources and nine mechanisms. The largest paired errors are on serial routes.",
  C: "Repeated dictionary lookups on flat rows. All issued decisions were STOP.",
  D: "Fixed-work loss on single 4T row forks. The comparator is 2.5 with identical worker demand.",
};
const studies = {
  A: "Merge and scheduling",
  B: "Row reuse and physical reads",
  C: "Repeated key service",
  D: "Single-fork scheduling",
};
const slug = (s) => s.split("/")[0];
const arm = (s) => s.split("/")[1];
const labels = {
  serial: "Serial route",
  "force map": "Force map",
  "schema reuse": "Schema reuse",
  alternate: "Alternating order",
  constant: "Static reversal",
  escape: "Key escaping",
  space: "Whitespace",
  runs: "Five-row runs",
  rare: "Rare rotation",
  rotate: "Per-row rotation",
  burst: "Seven-row runs",
  pages: "Page size",
};
const mechanism = (s) => labels[s] || capital(s);
let split = "B",
  mode = "pairs",
  rows = [],
  selected = -1;
const isPair = () => mode === "pairs";
const info = () => data[split];
function opts(id, a, preferred = "") {
  const el = $(id);
  el.replaceChildren(...a.map(([key, s]) => new Option(s, key)));
  if (a.some(([k]) => k === preferred)) el.value = preferred;
}
function overview() {
  const d = info(),
    ag = d.overall,
    ref = d.prior,
    o = d.outside,
    t = d.ties;
  $("studies").innerHTML = Object.entries(data)
    .map(
      ([id, s]) =>
        `<button data-key="${id}" aria-pressed="${id === split}"><small>${id} · ${v(s.model)}</small>${esc(s.topic)}</button>`,
    )
    .join("");
  $("title").textContent = studies[split];
  $("note").textContent = descriptions[split];
  $("verdict").textContent = d.passed ? "All gates passed" : "Gates failed";
  $("verdict").className = d.passed ? "good" : "bad";
  $("verdict").title = d.failures.map((k) => gates[k]).join(", ");
  const cards = [
    ["4T wall error", n(ag.wall4.median) + "%", "vs " + n(ref.wall4.median) + "% on " + v(d.old)],
    [
      "4T scaling error",
      n(ag.scale4.median) + "%",
      "vs " + n(ref.scale4.median) + "% on " + v(d.old),
    ],
    [
      "Paired error",
      n(d.all.delta_error_pp.median) + " pp",
      d.all.interval_hits + "/" + d.all.n + " in bounds",
    ],
    [
      "Larger effects",
      o.decided + " / " + o.n + " called",
      o.correct + " correct · " + o.abstained + " abstentions",
    ],
    ["Near ties", t.abstained + " / " + t.n + " abstained", "Measured within ±5%"],
  ];
  $("indicators").innerHTML = cards
    .map(
      ([k, x, y]) => `<section><p>${esc(k)}</p><b>${esc(x)}</b><small>${esc(y)}</small></section>`,
    )
    .join("");
  const failed = d.failures.map((k) => gates[k] || k);
  for (const [key, value] of Object.entries(d.checks))
    if (!value) failed.push(key.replaceAll("_", " "));
  $("identity").textContent =
    "Split " +
    split +
    " · " +
    Object.keys(d.arms).length +
    " workloads · " +
    d.pairs.length +
    " pairs · score SHA-256 " +
    d.sha;
  if (failed.length) $("note").textContent += " The trial failed on " + failed.join(" and ") + ".";
  endpoints();
}
function configure() {
  const d = info(),
    pair = isPair();
  $("pairs").setAttribute("aria-pressed", pair);
  $("walls").setAttribute("aria-pressed", !pair);
  $("search").value = "";
  opts(
    "group",
    pair
      ? [
          ["", "All mechanisms"],
          ...Array.from(new Set(d.pairs.map((c) => c.mechanism)))
            .sort()
            .map((x) => [x, mechanism(x)]),
        ]
      : [
          ["", "All sources"],
          ["public", "Public only"],
          ["generated", "Generated only"],
        ],
  );
  opts(
    "axis",
    pair
      ? [["", "All threads"], ...["1", "2", "4"].map((p) => [p, p + "T"])]
      : Object.entries(metrics),
    pair ? "" : "wall4",
  );
  let filters = [
    ["", "All results"],
    ["miss", "Interval misses"],
  ];
  if (pair)
    filters.push(
      ["tie", "Near ties"],
      ["outside", "Larger effects"],
      ["wrong", "Wrong actions"],
      ["changed", "Changed call"],
      ["flip", "Sign changed"],
      ["band", "Band changed"],
      ["GO", "GO"],
      ["STOP", "STOP"],
      ["ABSTAIN", "Abstain"],
    );
  else
    filters.push(
      ["lower", "Forecast low"],
      ["higher", "Forecast high"],
      ["regression", "Worse than prior"],
      ["flag", "Flagged"],
      ...(split === "D"
        ? [
            ["used", "New table"],
            ["fallback", "Fallback"],
          ]
        : []),
    );
  opts("filter", filters);
  opts("sort", [
    ["error", "Largest error"],
    ["small", pair ? "Closest to tie" : "Smallest error"],
    ["name", "Workload A–Z"],
  ]);
  filterRows();
}
function filterRows() {
  const d = info(),
    pair = isPair(),
    a = $("axis").value,
    g = $("group").value,
    f = $("filter").value;
  const search = $("search").value.trim().toLowerCase();
  let source = pair
    ? d.pairs.map((c) => ({ ...c, name: slug(c.base), err: Math.abs(c.error_pp) }))
    : Object.entries(d.arms).map(([name, w]) => {
        const actual = w.actual[a],
          pred = w.pred[a],
          prior = w.prior[a];
        return {
          name,
          actual,
          pred,
          prior,
          interval: w.bounds[a],
          err: Math.abs(100 * (pred / actual - 1)),
          public: w.public,
          schedule: w.schedule,
          flags: w.flags,
        };
      });
  rows = source.filter((c) => {
    if (
      ![c.name, c.base, c.candidate, c.mechanism]
        .filter(Boolean)
        .join(" ")
        .toLowerCase()
        .includes(search)
    )
      return false;
    if (pair && ((a && a !== c.p) || (g && g !== c.mechanism))) return false;
    if (!pair && g && (g === "public") !== c.public) return false;
    if (!f) return true;
    if (f === "miss") return miss(c);
    if (pair)
      return (
        {
          tie: tie(c.actual),
          outside: !tie(c.actual),
          wrong: wrong(c),
          changed: c.decision !== c.previous,
          flip: c.direction_flip,
          band: c.unstable_band,
        }[f] ?? c.decision === f
      );
    return {
      higher: c.pred > c.actual,
      lower: c.pred < c.actual,
      regression: Math.abs(c.pred - c.actual) > Math.abs(c.prior - c.actual),
      flag: c.flags.length > 0,
      used: c.schedule?.replaced,
      fallback: c.schedule && !c.schedule.replaced,
    }[f];
  });
  const order = $("sort").value;
  rows.sort((x, y) =>
    order === "name"
      ? x.name.localeCompare(y.name)
      : order === "small"
        ? pair
          ? Math.abs(x.actual) - Math.abs(y.actual)
          : x.err - y.err
        : y.err - x.err,
  );
  $("count").textContent = rows.length + " of " + source.length + (pair ? " pairs" : " workloads");
  $("download").disabled = rows.length === 0;
  $("selection").textContent = rows.length
    ? `Selected set · median error ${n(median(rows.map((c) => c.err)))}${pair ? " pp" : "%"} · ${rows.filter((c) => !miss(c)).length}/${rows.length} in bounds`
    : "";
  $("list").innerHTML = rows
    .map((c, i) => {
      const title = pair ? c.name + " · " + c.p + "T" : c.name.replace("/", " / ");
      const sub = pair
        ? mechanism(c.mechanism)
        : (c.public ? "Public" : "Generated") + " · " + metrics[a];
      const state = pair
        ? wrong(c)
          ? "Wrong " + c.decision
          : c.decision
        : miss(c)
          ? "Outside"
          : "In bounds";
      return `<button class="item" aria-pressed="false" data-index="${i}"><span class="line"><b>${esc(title)}</b><strong>${n(c.err)}${pair ? " pp" : "%"}</strong></span><span class="line"><small>${esc(sub)}</small><em class="${pair ? (wrong(c) ? "warn" : "") : miss(c) ? "warn" : ""}">${esc(state)}</em></span></button>`;
    })
    .join("");
  $("list").scrollTop = 0;
  selectRow(0);
}
function selectRow(i) {
  selected = i;
  for (const el of $("list").children) el.setAttribute("aria-pressed", +el.dataset.index === i);
  if (!rows.length) {
    $("detail").innerHTML =
      '<p class="empty">No measurements match these filters. Reset to see all results for this split.</p>';
    return;
  }
  if (isPair()) paired(rows[i]);
  else walls(rows[i]);
  draw();
}
function table(head, body) {
  return `<div class="scroll"><table><thead><tr>${head.map((h) => '<th scope="col">' + esc(h) + "</th>").join("")}</tr></thead><tbody>${body.map((r) => `<tr class="${r.highlight ? "current" : ""}">${r.map((x) => "<td>" + esc(x) + "</td>").join("")}</tr>`).join("")}</tbody></table></div>`;
}
function measurements(items) {
  return (
    '<div class="metric">' +
    items
      .map(
        ([k, v, cls]) =>
          `<div><small>${esc(k)}</small><strong class="${cls || ""}">${esc(v)}</strong></div>`,
      )
      .join("") +
    "</div>"
  );
}
function chart(pair) {
  return `<div class="chart"><div class="legend"><span><i class="key"></i>Measured</span><span><i class="key diamond"></i>Forecast</span><span><i class="key range"></i>Forecast range</span>${pair ? '<span><i class="key ties"></i>±5% tie</span>' : ""}</div><svg class="plot" role="img" aria-label="Measured value, forecast and sensitivity interval"></svg><div class="chartLegend"></div></div>`;
}
function draw() {
  const svg = document.querySelector(".plot");
  if (!svg || !rows.length) return;
  const c = rows[selected],
    pair = isPair(),
    a = $("axis").value;
  const scale = !pair && a.startsWith("scale");
  const format = pair ? (x) => pct(x, 1) : scale ? (x) => n(x, 3) + "×" : (x) => n(x, 3) + " ms";
  const [lo, hi] = c.interval;
  const values = [lo, hi, c.pred, c.actual, c.prior];
  if (pair) values.push(-5, 5, ...c.blocks);
  const x0 = pair ? Math.min(...values) : 0;
  const x1 = Math.max(...values);
  const span = Math.max(0.00001, x1 - x0);
  const left = x0 - (pair ? 0.015 * span : 0),
    right = x1 + 0.015 * span;
  const width = Math.max(180, svg.getBoundingClientRect().width);
  const margin = width < 400 ? 28 : 40,
    h = 110;
  const x = (t) => margin + ((width - 2 * margin) * (t - left)) / (right - left);
  const dot = (t) =>
    `<circle cx="${x(t)}" cy="78" r="3.5" fill="#fff" stroke="#546e77" stroke-width="1.8"/>`;
  const text = (p, y, t, anchor = "middle") =>
    `<text x="${p}" y="${y}" text-anchor="${anchor}">${esc(t)}</text>`;
  const line = (x, y, u, v, color, w) =>
    `<line x1="${x}" y1="${y}" x2="${u}" y2="${v}" stroke="${color}" stroke-linecap="round" stroke-width="${w}"/>`;
  const ticks = width < 390 ? 3 : 5;
  const unit = pair ? "%" : scale ? "×" : "";
  const digits = pair ? (span > 100 ? 0 : 1) : span < 1 ? 3 : span < 10 ? 2 : 1;
  let body = "";
  if (pair)
    body += `<rect x="${x(-5)}" y="5" width="${Math.max(1, x(5) - x(-5))}" height="78" fill="#eee7dd" rx="2"/>`;
  for (let i = 0; i < ticks; ++i) {
    const v = x0 + (i * span) / (ticks - 1);
    body += line(x(v), 7, x(v), 84, "#dce5e2", 1);
    body += text(x(v), 102, n(v, digits) + unit);
  }
  if (pair) body += line(x(0), 4, x(0), 85, "#948c78", 1);
  body += line(x(left), 30, x(right), 30, "#d6dfdc", 1);
  body += line(x(lo), 30, x(hi), 30, "#90aada", 7);
  body += line(x(lo), 23, x(lo), 37, "#285eb4", 1.5) + line(x(hi), 23, x(hi), 37, "#285eb4", 1.5);
  body += `<path transform="translate(${x(c.pred)} 30)" d="M0 -8L8 0L0 8L-8 0Z" fill="#285eb4" stroke="white" stroke-width="1.5"/>`;
  body +=
    line(x(c.actual), 21, x(c.actual), 55, "#177762", 1.6) +
    `<circle cx="${x(c.actual)}" cy="55" r="6.5" fill="#106c5b" stroke="#fff" stroke-width="1.5"/>`;
  if (pair) body += c.blocks.map(dot).join("");
  else body += `<path transform="translate(${x(c.prior)} 75)" d="M-5 4L0 -5L5 4Z" fill="#617983"/>`;
  svg.setAttribute("viewBox", `0 0 ${width} ${h}`);
  svg.innerHTML = body;
  svg.nextElementSibling.textContent =
    (pair ? "Open dots show individual blocks. " : "Gray triangle shows " + v(info().old) + ". ") +
    "Range " +
    format(lo) +
    " to " +
    format(hi) +
    " · " +
    (miss(c) ? "outside" : "inside") +
    " range.";
}
function stages(key, p) {
  const a = info().arms[key],
    i = ["1", "2", "4"].indexOf(p);
  const values = Object.entries(a.stages)
    .map(([k, rows]) => [k, ...rows[i]])
    .sort((a, b) => b[1] - a[1]);
  const body = values.map(([k, time, ir, tasks, groups, role]) => [
    k,
    role === "empty" ? "Covered zero" : n(time, 2),
    ir === null ? "—" : n(ir, 4),
    tasks ?? "—",
    groups ?? "—",
  ]);
  let note = "Worker time is already included. A visited stage may be serial with zero tasks.";
  if (a.flags.length) note += " Flags · " + a.flags.join(", ") + ".";
  if (p === "4" && a.schedule) {
    const s = a.schedule;
    note += s.replaced
      ? ` Fixed-work loss ${n(s.loss_ns / 1000, 1)} µs vs prior ${n(s.previous_loss_ns / 1000, 1)} µs. Loss dispersion ${n(s.dispersion_ns / 1000, 1)} µs.`
      : ` 2.5 retained · ${s.reason}.`;
  }
  return `<details><summary>Projected stages · ${esc(key)} · ${p}T</summary>${table(["Stage", "Wall µs", "Ir (M)", "Tasks", "Forks"], body)}<p class="sub">${esc(note)}</p></details>`;
}
function paired(c) {
  const d = info();
  const outcome = wrong(c) ? "Wrong " + c.decision : c.decision;
  const changed = c.previous !== c.decision;
  const tags = [
    tie(c.actual) ? "Near tie" : "Outside ±5%",
    c.parity ? "Outputs match" : "Parity failed",
  ];
  if (c.direction_flip) tags.push("Sign changed");
  if (c.unstable_band) tags.push("Crossed tie band");
  const diagnosis = !c.parity
    ? "Outputs do not match at this thread count. Decision blocked."
    : wrong(c)
      ? "This call fails the decision rule against the pooled measurement."
      : c.decision === "GO"
        ? "The forecast range favors adopting the candidate."
        : c.decision === "STOP"
          ? "The forecast range favors keeping the base."
          : tie(c.actual)
            ? "The model abstained on a measured near tie."
            : "The model abstained despite a larger pooled effect. The range overlaps the tie band.";
  const prior = `${v(d.old)} predicted ${pct(c.prior)}${changed ? " and issued " + c.previous : ""}.`;
  const ablate =
    c.duration !== undefined ? ` The duration control predicted ${pct(c.duration)}.` : "";
  const measured = [c.base, c.candidate].map((key, i) => {
    const t = d.arms[key],
      p = "wall" + c.p;
    return [
      (i ? "Candidate · " : "Base · ") + arm(key),
      n(t.actual[p], 4),
      n(t.pred[p], 4),
      pct(100 * (t.pred[p] / t.actual[p] - 1), 1),
      n(t.observed[c.p].iqr_ms, 4),
    ];
  });
  $("detail").innerHTML = `
    <div class="kicker">${esc(mechanism(c.mechanism))} · ${c.p}T · ${d.arms[c.base].public ? "Public" : "Generated"}</div>
    <div class="rightTitle"><h2>${esc(c.name)} &nbsp; ${esc(arm(c.base))} → ${esc(arm(c.candidate))}</h2><span class="badge ${wrong(c) ? "wrong" : c.decision.toLowerCase()}">${esc(outcome)}</span></div>
    <p class="sub">${esc(tags.join(" · "))}</p>
    ${measurements([
      ["Measured change", pct(c.actual), "minted"],
      ["Forecast · " + v(d.model), pct(c.pred), "azure"],
      ["Absolute error", n(c.err) + " pp"],
      ["Prior error", n(Math.abs(c.prior - c.actual)) + " pp"],
    ])}
    ${chart(true)}
    <div class="note ${wrong(c) || miss(c) ? "warn" : ""}">${esc(diagnosis + " " + prior + ablate)}</div>
    <div class="subheader"><h3>Wall time in ms</h3><small>Median of 24 calls per arm</small></div>
    ${table(["Workload", "Observed", "Forecast", "Error", "IQR"], measured)}
    <div class="subheader"><h3>Change by block</h3><small>Eight retained calls per arm</small></div>
    ${table(["Block 1", "Block 2", "Block 3", "Pooled"], [[...c.blocks.map((x) => pct(x)), pct(c.actual)]])}
    ${diagnostic(c)}
    ${stages(c.base, c.p)}${stages(c.candidate, c.p)}
  `;
}
function walls(c) {
  const d = info(),
    w = d.arms[c.name],
    a = $("axis").value,
    p = a.slice(-1);
  const scale = a.startsWith("scale");
  const fmt = (x) => n(x, 4) + (scale ? "×" : " ms");
  const points = Object.entries(metrics).map(([key, title]) => {
    const unit = key.startsWith("scale") ? "×" : "";
    const r = [
      title,
      n(w.actual[key], 4) + unit,
      n(w.pred[key], 4) + unit,
      n(w.prior[key], 4) + unit,
      pct(100 * (w.pred[key] / w.actual[key] - 1), 1),
    ];
    if (key === a) r.highlight = true;
    return r;
  });
  const text = scale
    ? "Time relative to the same arm at one thread. Smaller ratios indicate better scaling."
    : "Times are in milliseconds. A negative signed error means the forecast is too low.";
  $("detail").innerHTML = `
    <div class="kicker">${metrics[a]} · ${w.public ? "Public" : "Generated"} · ${v(d.model)}</div>
    <div class="rightTitle"><h2>${esc(c.name.replace("/", " / "))}</h2><span class="badge ${miss(c) ? "bad" : "good"}">${miss(c) ? "Interval miss" : "In bounds"}</span></div>
    <p class="sub">${esc(text)}</p>
    ${measurements([
      ["Measured", fmt(c.actual), "minted"],
      ["Forecast", fmt(c.pred), "azure"],
      ["Signed error", pct(100 * (c.pred / c.actual - 1))],
      ["Prior · " + v(d.old), fmt(c.prior)],
    ])}
    ${chart(false)}
    ${w.duration ? `<div class="note">The duration control projected ${fmt(w.duration[a])}. ${w.schedule.replaced ? "The fixed-work table applies to the 4T row stage." : "At 4T the 2.5 schedule was retained · " + esc(w.schedule.reason) + "."}</div>` : ""}
    <div class="subheader"><h3>Wall and scaling</h3><small>ms or ratio to 1T</small></div>
    ${table(["Metric", "Observed", "Forecast", v(d.old), "Error"], points)}
    <div class="subheader"><h3>${p}T · block medians</h3><small>Wall time in ms</small></div>
    ${table(["Block 1", "Block 2", "Block 3", "IQR"], [[...w.observed[p].medians.map((x) => n(x, 4)), n(w.observed[p].iqr_ms, 4)]])}
    ${stages(c.name, p)}
  `;
}
function download() {
  const d = info();
  const columns = isPair()
    ? [
        "split",
        "version",
        "mechanism",
        "source",
        "base",
        "candidate",
        "threads",
        "forecast_change_pct",
        "lower_pct",
        "upper_pct",
        "measured_change_pct",
        "signed_error_pp",
        "decision",
        "prior_version",
        "prior_forecast_pct",
        "prior_decision",
        "block1_pct",
        "block2_pct",
        "block3_pct",
        "sign_flip",
        "unstable_band",
        "parity",
      ]
    : [
        "split",
        "version",
        "workload",
        "source_type",
        "metric",
        "observed",
        "forecast",
        "lower",
        "upper",
        "prior_version",
        "prior_forecast",
        "absolute_error_pct",
      ];
  const values = rows.map((c) =>
    isPair()
      ? [
          split,
          d.model,
          c.mechanism,
          c.name,
          c.base,
          c.candidate,
          c.p,
          c.pred,
          ...c.interval,
          c.actual,
          c.error_pp,
          c.decision,
          d.old,
          c.prior,
          c.previous,
          ...c.blocks,
          c.direction_flip,
          c.unstable_band,
          c.parity,
        ]
      : [
          split,
          d.model,
          c.name,
          c.public ? "public" : "generated",
          $("axis").value,
          c.actual,
          c.pred,
          ...c.interval,
          d.old,
          c.prior,
          c.err,
        ],
  );
  const field = (v) => (typeof v === "number" ? v : '"' + String(v).replaceAll('"', '""') + '"');
  const body = [columns, ...values].map((r) => r.map(field).join(",")).join("\r\n") + "\r\n";
  const url = URL.createObjectURL(new Blob([body], { type: "text/csv;charset=utf-8" }));
  const a = document.createElement("a");
  a.download = `cfar-${split}-${mode}.csv`;
  a.href = url;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 5000);
}
$("studies").addEventListener("click", (e) => {
  const btn = e.target.closest("[data-key]");
  if (!btn) return;
  split = btn.dataset.key;
  overview();
  configure();
  $("studies").querySelector("[aria-pressed=true]").focus({ preventScroll: true });
});
for (const m of ["pairs", "walls"])
  $(m).addEventListener("click", () => {
    mode = m;
    configure();
  });
for (const el of ["axis", "group", "filter", "sort"]) $(el).addEventListener("change", filterRows);
$("search").addEventListener("input", filterRows);
$("clear").addEventListener("click", configure);
$("list").addEventListener("click", (e) => {
  const btn = e.target.closest("button[data-index]");
  if (!btn) return;
  selectRow(+btn.dataset.index);
});
$("list").addEventListener("keydown", (e) => {
  if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(e.key) || !rows.length) return;
  e.preventDefault();
  const i =
    e.key === "Home"
      ? 0
      : e.key === "End"
        ? rows.length - 1
        : Math.max(0, Math.min(rows.length - 1, selected + (e.key === "ArrowDown" ? 1 : -1)));
  selectRow(i);
  $("list").children[i].focus();
});
$("download").addEventListener("click", download);
window.addEventListener("resize", draw);
overview();
configure();
function endpoints() {
  const d = info();
  const axes = Object.entries(metrics).map(([m, name]) => {
    const s = d.overall[m],
      a = s.interval;
    return [
      name,
      n(d.prior[m].median) + "%",
      n(s.median) + "%",
      pct(s.signed_median),
      n(s.p90) + "%",
      n(s.max) + "%",
      a.hits + " / " + a.n,
      n(a.median_relative_width_pct) + "%",
    ];
  });
  const results = ["1", "2", "4"].map((p) => {
    const a = d.pairs.filter((c) => c.p === p),
      large = a.filter((c) => !tie(c.actual)),
      issued = large.filter((c) => c.decision !== "ABSTAIN");
    const ties = a.filter((c) => tie(c.actual));
    return [
      p + "T",
      a.length,
      issued.length + " / " + large.length,
      issued.filter((c) => !wrong(c)).length + " / " + issued.length,
      ties.filter((c) => c.decision === "ABSTAIN").length + " / " + ties.length,
      n(median(a.map((c) => Math.abs(c.error_pp)))) + " pp",
      a.filter((c) => !miss(c)).length + " / " + a.length,
      n(median(a.map((c) => c.interval[1] - c.interval[0]))) + " pp",
    ];
  });
  $("endpoints").innerHTML =
    "<h3>Wall and scaling · all workloads</h3>" +
    table(
      [
        "Endpoint",
        v(d.old) + " median",
        v(d.model) + " median",
        "Bias",
        "P90",
        "Max",
        "In bounds",
        "Width",
      ],
      axes,
    ) +
    "<h3>Paired decisions · all changes</h3>" +
    table(
      [
        "Threads",
        "Pairs",
        "Larger called",
        "Correct",
        "Ties abstained",
        "Error",
        "In bounds",
        "Width",
      ],
      results,
    ) +
    '<p class="sub">These tables cover the full split. Filters apply only to the list below. Wall and scaling widths are relative to the forecast. Paired widths are in percentage points.</p>';
}
function diagnostic(c) {
  if (!c.diagnostic) return "";
  const other = arm(c.candidate) === "plain" ? arm(c.base) : arm(c.candidate);
  const values = Object.entries(c.diagnostic).map(([m, a]) => [
    { separate: "Separate", blocked: "Blocked", mixed: "Interleaved" }[m],
    pct(a[0]),
    pct(a[1]),
    n(a[2]) + " pp",
  ]);
  return `<details class="diagnostic"><summary>Post-score control · same inputs under different pool conditions</summary><p>Each measurement below compares <strong>${esc(other)} relative to plain</strong>, including when the scored comparison ran in reverse. The alias is another copy of plain. Each method has 12 rounds of 12 retained calls per label, with all three buffers resident.</p>${table(["Condition", "Change", "Alias", "Round IQR"], values)}<p>These follow-up measurements change both sampling and memory history. The original score stands.</p></details>`;
}
