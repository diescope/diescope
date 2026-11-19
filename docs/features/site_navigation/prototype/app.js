// Every page of docs/features/site_navigation, drawn from the fixture sets' list rows. The
// site is static pages at path addresses; here the fragment after `#` stands in for the path.

const FIXTURES = "/fixtures";
const PAGE_SIZE = 50;
const HOME_SIZE = 10;
const PARTIAL_BELOW = 0.9;

const DATA_CHOICES = {
  all: ["real", "synthetic"],
  real: ["real"],
  synthetic: ["synthetic"],
  empty: [],
};

const esc = (text) => String(text ?? "").replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);

// As `run` prints a value: a trace above 0 never reads as nothing, and -0 never shows.
const display = (v) => (v > 0 && v < 0.05 ? "<0.1" : (Math.round(v * 10) / 10 + 0).toFixed(1));
const percent = (v) => (v == null ? "" : `${display(v)}%`);
const duration = (s) => `${s.toFixed(1)} s`;
const day = (unixS) => new Date(unixS * 1000).toISOString().slice(0, 10);
const count = (n, noun) => `${n.toLocaleString("en-US")} ${noun}${n === 1 ? "" : "s"}`;
const isPartial = (run) => run.chip_coverage != null && run.chip_coverage < PARTIAL_BELOW;

const words = (text) => text.toLowerCase().match(/[a-z0-9]+/g) ?? [];
const gpuSlug = (name) => name.toLowerCase().replace(/[^a-z0-9]+/g, "-");

const runHref = (run) => `#/r/${run.address}`;
const hardwareHref = (slug) => `#/hardware/${slug}`;
const workloadHref = (slug) => `#/workloads/${slug}`;

function hrefWith(path, params, changes) {
  const next = new URLSearchParams(params);

  for (const [key, value] of Object.entries(changes)) {
    value == null || value === "" ? next.delete(key) : next.set(key, value);
  }

  const query = next.toString();
  return `#${path}${query ? `?${query}` : ""}`;
}

async function fixtureRows(set) {
  const response = await fetch(`${FIXTURES}/${set}.json`);

  if (!response.ok) {
    throw new Error(`${FIXTURES}/${set}.json answered ${response.status}`);
  }

  return (await response.json()).map((row) => ({ ...row, set }));
}

// The generator writes each workload's address, as the site's build will, so the page
// hashes nothing and runs on any origin, secure or not.
async function loadRuns(sets) {
  const rows = (await Promise.all(sets.map(fixtureRows))).flat();

  return rows.map((r) => ({
    ...r,
    workload: r.command.join(" "),
    workloadSlug: r.workload_slug,
    gpuSlug: gpuSlug(r.gpu),
    words: new Set(words(`${r.gpu} ${r.command.join(" ")}`)),
  }));
}

const distinct = (values) => [...new Set(values)];

function hardware(runs) {
  return [...Map.groupBy(runs, (r) => r.gpuSlug)]
    .map(([slug, rows]) => ({
      slug,
      name: rows[0].gpu,
      architecture: distinct(rows.map((r) => r.architecture)).join(", "),
      chips: distinct(rows.map((r) => r.chip)).join(", "),
      runs: rows.length,
    }))
    .sort((a, b) => b.runs - a.runs || a.name.localeCompare(b.name));
}

function workloads(runs) {
  return [...Map.groupBy(runs, (r) => r.workloadSlug)].map(([slug, rows]) => ({
    slug,
    workload: rows[0].workload,
    gpus: distinct(rows.map((r) => r.gpu)).length,
    runs: rows.length,
    latest: Math.max(...rows.map((r) => r.created_unix_s)),
  }));
}

const newestRunFirst = (a, b) => b.created_unix_s - a.created_unix_s || a.address.localeCompare(b.address);
const newestWorkloadFirst = (a, b) => b.latest - a.latest || a.slug.localeCompare(b.slug);

const compareValues = (a, b) =>
  typeof a === "number" ? a - b : a.localeCompare(b, "en", { sensitivity: "base", numeric: true });

function sorted(items, column, dir, tiebreak) {
  const sign = dir === "asc" ? 1 : -1;
  return items.toSorted((a, b) => sign * compareValues(column.value(a), column.value(b)) || tiebreak(a, b));
}

function listState(params, columns, fallback) {
  const sortable = columns.filter((c) => c.first);
  const column = sortable.find((c) => c.key === params.get("sort")) ?? sortable.find((c) => c.key === fallback);
  const dir = ["asc", "desc"].includes(params.get("dir")) ? params.get("dir") : column.first;
  const page = Math.max(1, parseInt(params.get("page"), 10) || 1);
  return { column, dir, page };
}

const onPage = (items, page) => items.slice((page - 1) * PAGE_SIZE, page * PAGE_SIZE);

const FILTERS = [
  { key: "gpu", label: "GPU", value: (r) => r.gpu },
  { key: "architecture", label: "Architecture", value: (r) => r.architecture },
  { key: "limiting", label: "Limiting unit", value: (r) => r.limiting_unit },
  { key: "contributor", label: "Contributor", value: (r) => r.submitter },
];

const matchesSearch = (run, query) => words(query).every((w) => run.words.has(w));

const matchesFilters = (run, params, except) =>
  FILTERS.every((f) => f.key === except || !params.get(f.key) || f.value(run) === params.get(f.key));

const narrowed = (runs, params, except = null) =>
  runs.filter((r) => matchesSearch(r, params.get("q") ?? "") && matchesFilters(r, params, except));

// Each value present among the runs the other filters and the search leave, with its count.
// A run with no value, an anonymous run's contributor among them, counts under none.
function facet(runs, filter, params) {
  const present = narrowed(runs, params, filter.key).filter((r) => filter.value(r) != null);
  return [...Map.groupBy(present, filter.value)]
    .map(([value, rows]) => [value, rows.length])
    .sort((a, b) => compareValues(a[0], b[0]));
}

const link = (href, text, extra = "") =>
  `<a href="${href}" class="underline-offset-2 hover:underline ${extra}">${esc(text)}</a>`;

// Run lists cut a long command, and the whole of it shows on hover and on its page.
const commandLink = (slug, command) =>
  `<a href="${workloadHref(slug)}" title="${esc(command)}" class="inline-block max-w-[32ch] truncate align-bottom font-mono underline-offset-2 hover:underline">${esc(command)}</a>`;

const muted = (text) => `<p class="mt-1 text-muted">${esc(text)}</p>`;

// `share` marks a unit that is not the limiting one.
const SWATCH = { die: "bg-die", share: "bg-die/40", active: "bg-active", idle: "bg-idle" };

// One cell per `100 / cells` percent: DIE-Util's cells, then GPU-Util's beyond them, then the
// idle rest. A run whose DIE-Util tops its GPU-Util has no gray.
function cellStates(die, gpu, cells) {
  const busy = Math.round(((die ?? 0) * cells) / 100);
  const active = Math.max(busy, Math.round(((gpu ?? 0) * cells) / 100));
  return Array.from({ length: cells }, (_, i) => (i < busy ? "die" : i < active ? "active" : "idle"));
}

const drawCells = (states, cellClass) => states.map((s) => `<span class="${cellClass} ${SWATCH[s]}"></span>`).join("");
const swatch = (state) => `<span aria-hidden="true" class="inline-block size-2 ${SWATCH[state]}"></span>`;

const cellBar = (run, cells = 25) =>
  `<span aria-hidden="true" class="inline-flex gap-px align-middle">${drawCells(cellStates(run.die_util_pct, run.gpu_util_pct, cells), "h-3 w-1")}</span>`;

const partialBadge = (run) =>
  isPartial(run) ? `<span class="rounded border border-line px-1 text-xs font-normal text-muted">Partial</span>` : "";

const LEGEND = `<p class="mb-1 flex justify-end gap-4 text-xs text-muted">${[
  ["die", "DIE-Util"],
  ["active", "GPU-Util"],
  ["idle", "Idle"],
].map(([state, label]) => `<span class="flex items-center gap-1">${swatch(state)}${label}</span>`).join("")}</p>`;

// Bar, number and badge each keep a fixed slot, so a run's badge never shifts its bar.
const dieCell = (run) =>
  `<span class="inline-grid grid-cols-[auto_4.5rem_4rem] items-center gap-2">${cellBar(run)}<span class="text-right font-mono text-base font-semibold text-die">${percent(run.die_util_pct)}</span><span class="text-left">${partialBadge(run)}</span></span>`;

// A column sorts when it says which way it sorts `first`. Results don't: a low DIE-Util
// says how well software fits a chip, not that the chip is worse.
const RUN_COLUMNS = [
  { key: "date", label: "Date", value: (r) => r.created_unix_s, first: "desc", cell: (r) => link(runHref(r), day(r.created_unix_s)) },
  { key: "gpu", label: "GPU", value: (r) => r.gpu, first: "asc", cell: (r) => link(hardwareHref(r.gpuSlug), r.gpu) },
  { key: "workload", label: "Workload", value: (r) => r.workload, first: "asc", cell: (r) => commandLink(r.workloadSlug, r.workload) },
  { key: "duration", label: "Duration", value: (r) => r.elapsed_s, first: "desc", numeric: true, cell: (r) => duration(r.elapsed_s) },
  { key: "gpu-util", label: "GPU-Util", numeric: true, cell: (r) => `<span class="font-mono text-xs text-muted">${percent(r.gpu_util_pct)}</span>` },
  { key: "die-util", label: "DIE-Util", cell: dieCell },
  { key: "limiting", label: "Limiting unit", cell: (r) => esc(r.limiting_unit) },
];

const WORKLOAD_COLUMNS = [
  { key: "workload", label: "Workload", value: (w) => w.workload, first: "asc", wraps: true, cell: (w) => link(workloadHref(w.slug), w.workload, "font-mono") },
  { key: "gpus", label: "GPUs", value: (w) => w.gpus, first: "desc", numeric: true, cell: (w) => w.gpus },
  { key: "runs", label: "Runs", value: (w) => w.runs, first: "desc", numeric: true, cell: (w) => w.runs },
  { key: "latest", label: "Latest", value: (w) => w.latest, first: "desc", cell: (w) => day(w.latest) },
];

const align = (column) => (column.numeric ? "text-right tabular-nums" : "text-left");

// Sorts by `column`, or turns the sort around when `column` is the one sorted by.
function sortLink(column, { state, path, params }) {
  const active = column === state.column;
  const dir = active ? (state.dir === "asc" ? "desc" : "asc") : column.first;
  const arrow = active ? (state.dir === "asc" ? " ↑" : " ↓") : "";
  return `<a href="${hrefWith(path, params, { sort: column.key, dir, page: null })}" class="hover:text-ink">${esc(column.label)}${arrow}</a>`;
}

function headerCell(column, sorting) {
  const base = `px-2 py-2 font-medium text-muted whitespace-nowrap ${align(column)}`;

  if (!sorting || !column.first) {
    return `<th scope="col" class="${base}">${esc(column.label)}</th>`;
  }

  const { state } = sorting;
  const ariaSort = column === state.column ? (state.dir === "asc" ? "ascending" : "descending") : "none";
  return `<th scope="col" aria-sort="${ariaSort}" class="${base}">${sortLink(column, sorting)}</th>`;
}

function table(items, columns, { rowHref = null, sorting = null } = {}) {
  const head = columns.map((c) => headerCell(c, sorting)).join("");
  const body = items
    .map((item) => {
      const cells = columns.map((c) => `<td class="px-2 py-1.5 ${c.wraps ? "wrap-anywhere" : "whitespace-nowrap"} ${align(c)}">${c.cell(item)}</td>`);
      const opens = rowHref ? ` data-opens="${rowHref(item)}" class="cursor-pointer border-t border-line hover:bg-wash"` : ` class="border-t border-line"`;
      return `<tr${opens}>${cells.join("")}</tr>`;
    })
    .join("");
  return `<div class="overflow-x-auto"><table class="w-full border-collapse"><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>`;
}

function pager(total, page, path, params) {
  const pages = Math.ceil(total / PAGE_SIZE);

  if (pages <= 1) {
    return "";
  }

  const near = [1, pages, page - 2, page - 1, page, page + 1, page + 2];
  const shown = distinct(near).filter((p) => p >= 1 && p <= pages).sort((a, b) => a - b);
  const pageLink = (p, text) => link(hrefWith(path, params, { page: p === 1 ? null : p }), text);
  const numbers = shown.flatMap((p, i) => [
    i > 0 && p - shown[i - 1] > 1 ? `<span class="text-muted">…</span>` : "",
    p === page ? `<span aria-current="page" class="font-semibold">${p}</span>` : pageLink(p, p),
  ]);
  const previous = page > 1 ? pageLink(page - 1, "‹ Previous") : "";
  const next = page < pages ? pageLink(page + 1, "Next ›") : "";
  return `<nav aria-label="Pages" class="mt-4 flex flex-wrap items-center gap-3">${previous}${numbers.join("")}${next}</nav>`;
}

// Narrower than the table, a run reads as two lines: what ran and its DIE-Util, then the
// rest and its GPU-Util. The whole row is one link, so no small target sits inside it.
function runItem(run, omit) {
  const shows = (key) => !omit.includes(key);
  const title = shows("workload") ? run.workload : run.gpu;
  const gpu = shows("workload") && shows("gpu") ? run.gpu : null;
  const meta = [day(run.created_unix_s), gpu, duration(run.elapsed_s), run.limiting_unit].filter(Boolean).join(" · ");
  return `<li class="border-t border-line"><a href="${runHref(run)}" class="grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-3 gap-y-1 px-1 py-2 hover:bg-wash">`
    + `<span class="truncate ${shows("workload") ? "font-mono" : ""}">${esc(title)}</span>`
    + `<span class="flex items-baseline justify-end gap-1 font-mono text-base font-semibold text-die">${partialBadge(run)}${percent(run.die_util_pct)}</span>`
    + `<span class="truncate text-xs text-muted">${esc(meta)}</span>`
    + `<span class="flex items-center justify-end gap-2 text-xs text-muted">${cellBar(run, 20)}<span class="w-12 text-right font-mono">${percent(run.gpu_util_pct)}</span></span></a></li>`;
}

// The table from 1280 px up; below that, two-line rows sorted from a line of links.
function runRows(rows, omit, sorting = null) {
  const columns = RUN_COLUMNS.filter((c) => !omit.includes(c.key));
  const sorts = sorting ? columns.filter((c) => c.first).map((c) => sortLink(c, sorting)) : [];
  const sortLine = sorts.length ? `<p class="mb-2 flex flex-wrap gap-x-3 text-xs text-muted xl:hidden">Sort: ${sorts.join("")}</p>` : "";
  const wide = `<div class="hidden xl:block">${table(rows, columns, { rowHref: runHref, sorting })}</div>`;
  return LEGEND + sortLine + wide + `<ul class="xl:hidden">${rows.map((r) => runItem(r, omit)).join("")}</ul>`;
}

// One sorted page of runs, and the links to the others.
function runList(runs, path, params, omit = []) {
  const state = listState(params, RUN_COLUMNS, "date");
  const rows = onPage(sorted(runs, state.column, state.dir, newestRunFirst), state.page);
  return runRows(rows, omit, { state, path, params }) + pager(runs.length, state.page, path, params);
}

const heading = (text, extra = "") => `<h1 class="text-xl font-semibold tracking-tight ${extra}">${esc(text)}</h1>`;
const section = (title, body) => `<section class="mt-8"><h2 class="mb-2 text-base font-semibold">${esc(title)}</h2>${body}</section>`;

function homePage(runs) {
  if (!runs.length) {
    return `<p>No runs yet.</p>`;
  }

  const recent = runs.toSorted(newestRunFirst).slice(0, HOME_SIZE);
  const gpus = hardware(runs).map((g) => `<li>${link(hardwareHref(g.slug), g.name)} · ${count(g.runs, "run")}</li>`);
  const all = workloads(runs);
  const popular = all.toSorted((a, b) => b.runs - a.runs || newestWorkloadFirst(a, b)).slice(0, HOME_SIZE);
  const commands = popular.map(
    (w) => `<li>${link(workloadHref(w.slug), w.workload, "font-mono")} · ${count(w.gpus, "GPU")} · ${count(w.runs, "run")}</li>`,
  );

  return [
    section("Recent runs", runRows(recent, []) + `<p class="mt-2">${link("#/runs", `All ${count(runs.length, "run")}`)}</p>`),
    `<div class="grid gap-x-12 md:grid-cols-2">`,
    section("Hardware", `<ul class="space-y-1 wrap-anywhere">${gpus.join("")}</ul>`),
    section("Workloads", `<ul class="space-y-1 wrap-anywhere">${commands.join("")}</ul><p class="mt-2">${link("#/workloads", `All ${count(all.length, "workload")}`)}</p>`),
    `</div>`,
  ].join("");
}

function filterSelect(runs, filter, params) {
  const chosen = params.get(filter.key) ?? "";
  const options = facet(runs, filter, params).map(
    ([value, n]) => `<option value="${esc(value)}"${value === chosen ? " selected" : ""}>${esc(value)} (${n.toLocaleString("en-US")})</option>`,
  );
  return `<label class="flex flex-col gap-1 text-muted">${esc(filter.label)}<select data-filter="${filter.key}" class="rounded border border-line bg-page px-1 py-1 text-ink"><option value="">All</option>${options.join("")}</select></label>`;
}

function runsPage(runs, params, path) {
  const shown = narrowed(runs, params);
  const query = params.get("q") ?? "";
  const filtering = FILTERS.some((f) => params.get(f.key));
  const total = shown.length === runs.length ? count(runs.length, "run") : `${shown.length.toLocaleString("en-US")} of ${count(runs.length, "run")}`;
  const unfiltered = Object.fromEntries(FILTERS.map((f) => [f.key, null]));
  const clear = filtering ? link(hrefWith(path, params, { ...unfiltered, page: null }), "Clear filters") : "";
  const filters = `<div class="mt-4 flex flex-wrap items-end gap-3">${FILTERS.map((f) => filterSelect(runs, f, params)).join("")}${clear}</div>`;
  const list = shown.length ? runList(shown, path, params) : `<p class="mt-4">No runs match${query ? ` "${esc(query)}"` : ""}.</p>`;
  return heading("Runs") + muted(total) + filters + `<div class="mt-4">${list}</div>`;
}

function hardwarePage(runs, params, path, slug) {
  const gpu = hardware(runs).find((g) => g.slug === slug);

  if (!gpu) {
    return notFoundPage();
  }

  const rows = runs.filter((r) => r.gpuSlug === slug);
  return heading(gpu.name) + muted(`${gpu.architecture} · ${gpu.chips} · ${count(gpu.runs, "run")}`) + `<div class="mt-4">${runList(rows, path, params, ["gpu"])}</div>`;
}

function workloadsPage(runs, params, path) {
  const all = workloads(runs);
  const state = listState(params, WORKLOAD_COLUMNS, "runs");
  const rows = onPage(sorted(all, state.column, state.dir, newestWorkloadFirst), state.page);
  const list = table(rows, WORKLOAD_COLUMNS, { sorting: { state, path, params } }) + pager(all.length, state.page, path, params);
  return heading("Workloads") + muted(count(all.length, "workload")) + `<div class="mt-4">${list}</div>`;
}

function workloadPage(runs, params, path, slug) {
  const workload = workloads(runs).find((w) => w.slug === slug);

  if (!workload) {
    return notFoundPage();
  }

  const rows = runs.filter((r) => r.workloadSlug === slug);
  return heading(workload.workload, "font-mono") + muted(`${count(workload.gpus, "GPU")} · ${count(workload.runs, "run")}`) + `<div class="mt-4">${runList(rows, path, params, ["workload"])}</div>`;
}

const REPORT_FILES = ["report.json", "samples.csv", "gpu_util.csv"];

const fetched = (url, as) => fetch(url).then((r) => (r.ok ? r[as]() : null), () => null);
const valueText = (v, unit = "%") => (v == null ? "n/a" : `${display(v)}${unit}`);

const runTrail = (run) =>
  `<nav aria-label="Trail" class="text-muted">${link("#/", "Diescope")} / ${link(hardwareHref(run.gpuSlug), run.gpu)} / ${link(workloadHref(run.workloadSlug), run.workload, "font-mono")}</nav>`;

const runTitle = (run) =>
  `<h1 class="mt-3 text-2xl font-semibold tracking-tight"><span class="font-mono">${esc(run.workload)}</span> <span class="font-normal text-muted">on</span> ${esc(run.gpu)}</h1>`;

function byline(run) {
  const submitter = run.submitter
    ? `Submitted by ${link(`https://github.com/${encodeURIComponent(run.submitter)}`, `@${run.submitter}`)}`
    : "Submitted anonymously";
  const files = run.set === "synthetic" ? ["report.json"] : REPORT_FILES;
  const downloads = files.map((f) => link(`${FIXTURES}/${run.set}/${run.address}/${f}`, f, "text-muted"));
  return `<p class="mt-1 flex flex-wrap gap-x-3"><span>${submitter}</span><span class="text-line">|</span>${downloads.join("")}</p>`;
}

// As `view` heads a run that didn't exit 0.
function statusLine(report) {
  const status = [
    report.exit_code ? `Exit code ${report.exit_code}` : "",
    report.killed_by_signal != null ? `Killed by signal ${report.killed_by_signal}` : "",
    report.stopped_by_signal != null ? `Stopped by signal ${report.stopped_by_signal}` : "",
  ].filter(Boolean);
  return status.length ? `<p class="mt-2 font-semibold">${esc(status.join(" · "))}</p>` : "";
}

function dieGrid(results) {
  const label = `GPU-Util ${valueText(results.gpu_util_pct)}, DIE-Util ${valueText(results.die_util_pct)}, one cell per percent`;
  return `<figure class="w-48 shrink-0"><div role="img" aria-label="${esc(label)}" class="grid grid-cols-10 gap-0.5 border border-line p-1">${drawCells(cellStates(results.die_util_pct, results.gpu_util_pct, 100), "aspect-square")}</div><figcaption class="mt-1 text-xs text-muted">One cell per percent. Not a chip layout.</figcaption></figure>`;
}

const figureLabel = (label, states) => `<p class="flex items-center gap-1 text-xs text-muted">${states.map(swatch).join("")}${esc(label)}</p>`;
const bigFigure = (label, states, value, tone) => `<div>${figureLabel(label, states)}<p class="font-mono text-5xl font-semibold tracking-tight ${tone}">${valueText(value)}</p></div>`;
const smallFigure = (label, states, value) => `<div>${figureLabel(label, states)}<p class="font-mono text-base">${esc(value)}</p></div>`;

// GPU-Util beyond DIE-Util is time the GPU ran work that left the chip underused.
function headlineFigures(results) {
  const { gpu_util_pct: gpu, die_util_pct: die } = results;
  const limiting = results.limiting_class ? `${results.limiting_unit} (${results.limiting_class}-limited)` : results.limiting_unit;
  return [
    bigFigure("GPU-Util (nvidia-smi)", ["active", "die"], gpu, "text-muted"),
    bigFigure("DIE-Util (diescope)", ["die"], die, "text-die"),
    die != null && gpu > die ? smallFigure("Active but underused", ["active"], valueText(gpu - die, " points")) : "",
    gpu != null ? smallFigure("Idle", ["idle"], valueText(100 - gpu, " points")) : "",
    limiting ? smallFigure("Limiting unit", [], limiting) : "",
  ].join("");
}

const busiestEngine = (results) =>
  (results.units ?? []).filter((u) => u.class === "engine").toSorted((a, b) => b.pct - a.pct)[0]?.name ?? "";

// The rows `view` prints under DIE-Util.
function shares(results) {
  const box = (label, value) => `<div class="bg-page p-3"><dt class="text-xs text-muted">${label}</dt><dd class="font-mono">${esc(value)}</dd></div>`;
  return `<dl class="mt-5 grid grid-cols-2 gap-px border border-line bg-line sm:grid-cols-4">${[
    box("Compute", valueText(results.compute_util_pct)),
    box("Memory", valueText(results.memory_util_pct)),
    box("Engines", `${valueText(results.engine_util_pct)} ${busiestEngine(results)}`),
    box("Utilization gap", valueText(results.gap_points, " points")),
  ].join("")}</dl>`;
}

function ranLine(report) {
  const coverage = report.results.chip_coverage;
  const partial = coverage != null && coverage < PARTIAL_BELOW ? `, partial (counters covered ${display(coverage * 100)}% of the run)` : "";
  return `ran ${report.elapsed_s.toFixed(1)} s on ${report.gpu.name} (${report.gpu.chip})${partial}`;
}

const notesList = (notes) =>
  notes.length ? `<ul class="mt-4 list-disc space-y-1 pl-5 text-muted">${notes.map((n) => `<li>${esc(n)}</li>`).join("")}</ul>` : "";

function summaryPanel(report) {
  const figures = `<div class="flex flex-wrap gap-x-12 gap-y-6">${dieGrid(report.results)}<div class="grid content-start gap-4">${headlineFigures(report.results)}</div></div>`;
  return `<div class="mt-6 rounded border border-line p-5">${figures}${shares(report.results)}<p class="mt-4">${esc(ranLine(report))}</p>${notesList(report.notes)}</div>`;
}

// `view` draws the chart; the site shows the same figure.
function overTime(run, viewHtml) {
  const figure = viewHtml && new DOMParser().parseFromString(viewHtml, "text/html").querySelector("figure");
  const missing = run.set === "synthetic" ? "A synthetic run has no samples, so no chart." : "Render the view pages, as the README says, for the chart.";
  const body = figure ? `<div class="max-w-3xl [&_figcaption]:mt-1 [&_figcaption]:text-xs [&_figcaption]:text-muted [&_text]:fill-current">${figure.outerHTML}</div>` : muted(missing);
  return section("Over time", body);
}

function unitRow(unit, limiting) {
  const filled = Math.round((unit.pct ?? 0) / 2);
  const states = Array.from({ length: 50 }, (_, i) => (i < filled ? (limiting ? "die" : "share") : "idle"));
  const bar = drawCells(states, "h-3 w-1.5");
  return `<tr><th scope="row" class="py-1 pr-4 text-left font-normal">${esc(unit.name)}</th><td class="hidden sm:table-cell"><span aria-hidden="true" class="flex gap-px">${bar}</span></td><td class="pl-4 text-right font-mono tabular-nums">${percent(unit.pct)}</td><td class="pl-3 text-xs text-muted">${limiting ? "Limiting unit" : ""}</td></tr>`;
}

function unitThroughput(results) {
  const units = results.units ?? [];

  if (!units.length) {
    return "";
  }

  const rows = units.map((u) => unitRow(u, u.name === results.limiting_unit)).join("");
  return section("Unit throughput", `<table>${rows}</table><p class="mt-2 text-xs text-muted">DIE-Util takes the busiest unit in each sample, so it can exceed every unit's average.</p>`);
}

async function runPage(runs, params, path, address) {
  const run = runs.find((r) => r.address === address);
  const [report, viewHtml] = await Promise.all([
    run && fetched(`${FIXTURES}/${run.set}/${run.address}/report.json`, "json"),
    run && run.set !== "synthetic" && fetched(`${FIXTURES}/view/${run.address}.html`, "text"),
  ]);

  if (!report) {
    return notFoundPage();
  }

  return [runTrail(run), runTitle(run), byline(run), statusLine(report), summaryPanel(report), overTime(run, viewHtml), unitThroughput(report.results)].join("");
}

const notFoundPage = () => `<p>Nothing at this address.</p>`;

const ROUTES = [
  [/^\/$/, homePage],
  [/^\/runs$/, runsPage],
  [/^\/hardware\/([a-z0-9-]+)$/, hardwarePage],
  [/^\/workloads$/, workloadsPage],
  [/^\/workloads\/([a-z0-9-]+)$/, workloadPage],
  [/^\/r\/([0-9a-f]{12})$/, runPage],
];

function currentAddress() {
  const [path, query = ""] = (window.location.hash.slice(1) || "/").split("?");
  return { path, params: new URLSearchParams(query) };
}

async function render(runs, previousPath) {
  const { path, params } = currentAddress();
  const [pattern, page] = ROUTES.find(([p]) => p.test(path)) ?? [null, notFoundPage];
  const captures = pattern ? pattern.exec(path).slice(1) : [];
  document.querySelector("#page").innerHTML = await page(runs, params, path, ...captures);
  document.querySelector("#search [name=q]").value = path === "/runs" ? (params.get("q") ?? "") : "";

  if (path !== previousPath) {
    window.scrollTo(0, 0);
  }

  return path;
}

function dataChoice() {
  const asked = new URLSearchParams(window.location.search).get("data");
  return Object.hasOwn(DATA_CHOICES, asked ?? "") ? asked : "all";
}

function choiceSelect(choice) {
  const select = document.querySelector("#set");
  select.innerHTML = Object.keys(DATA_CHOICES).map((c) => `<option${c === choice ? " selected" : ""}>${c}</option>`).join("");
  select.addEventListener("change", () => {
    window.location.search = `?data=${select.value}`;
  });
}

function wireEvents() {
  const page = document.querySelector("#page");

  page.addEventListener("click", (event) => {
    const row = event.target.closest("tr[data-opens]");

    if (row && !event.target.closest("a")) {
      window.location.hash = row.dataset.opens.slice(1);
    }
  });

  page.addEventListener("change", (event) => {
    const select = event.target.closest("select[data-filter]");

    if (select) {
      const { path, params } = currentAddress();
      window.location.hash = hrefWith(path, params, { [select.dataset.filter]: select.value, page: null }).slice(1);
    }
  });

  document.querySelector("#search").addEventListener("submit", (event) => {
    event.preventDefault();
    const { path, params } = currentAddress();
    const q = new FormData(event.target).get("q");
    window.location.hash = hrefWith("/runs", path === "/runs" ? params : new URLSearchParams(), { q, page: null }).slice(1);
  });
}

async function main() {
  const choice = dataChoice();
  choiceSelect(choice);
  wireEvents();

  try {
    const runs = await loadRuns(DATA_CHOICES[choice]);
    let shownPath = await render(runs, null);
    // The path shown last decides whether the next page starts at the top.
    window.addEventListener("hashchange", async () => {
      shownPath = await render(runs, shownPath);
    });
  } catch (error) {
    document.querySelector("#page").innerHTML = `<p>${esc(error.message)}. Build the fixtures and serve the repository root, as docs/features/site_navigation/README.md says.</p>`;
  }
}

main();
