use anyhow::Result;

use crate::model::ScanResult;

/// Render a self-contained, offline-capable interactive HTML dashboard.
/// Embeds `ScanResult` (`schema_version: 1`) directly in `<script id="hot-potato-data" type="application/json">`.
pub fn render_html_dashboard(scan: &ScanResult) -> Result<String> {
    let raw_json = serde_json::to_string(scan)?;
    let safe_json = raw_json.replace("</", "<\\/");
    let title = format!("Hot Potato — {}", escape_html(&scan.meta.repo));

    Ok(HTML_TEMPLATE
        .replace("__TITLE__", &title)
        .replace("__HOT_POTATO_JSON__", &safe_json))
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

const HTML_TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>__TITLE__</title>
<style>
  :root {
    --bg: #f8fafc; --surface: #ffffff; --surface-subtle: #f1f5f9;
    --border: #e2e8f0; --border-strong: #cbd5e1;
    --ink: #0f172a; --ink-muted: #475569; --ink-faint: #64748b;
    --crimson: #dc2626; --crimson-bg: #fef2f2;
    --amber: #d97706; --amber-bg: #fffbeb;
    --orange: #ea580c; --orange-bg: #fff7ed;
    --blue: #2563eb; --blue-bg: #eff6ff;
    --green: #15803d; --green-bg: #f0fdf4;
    --mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    --sans: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
  }
  * { box-sizing: border-box; }
  body { margin: 0; background: var(--bg); color: var(--ink); font-family: var(--sans); font-size: 14px; line-height: 1.5; }
  .num { font-variant-numeric: tabular-nums; font-family: var(--mono); }
  .mono { font-family: var(--mono); }
  .wrap { max-width: 1360px; margin: 0 auto; padding: 20px 24px 56px; }
  header { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 12px; padding-bottom: 14px; border-bottom: 1px solid var(--border); margin-bottom: 18px; }
  header h1 { margin: 0; font-size: 20px; font-weight: 700; letter-spacing: -0.02em; }
  .meta-row { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px; }
  .pill { padding: 2px 8px; border-radius: 4px; background: var(--surface); border: 1px solid var(--border); font-family: var(--mono); font-size: 11px; color: var(--ink-muted); }
  .btn { cursor: pointer; padding: 7px 12px; border-radius: 6px; border: 1px solid var(--border-strong); background: var(--surface); color: var(--ink); font-size: 12px; font-weight: 600; }
  .btn:hover { background: var(--surface-subtle); }
  .btn-primary { background: var(--ink); color: #fff; border-color: var(--ink); }
  .btn-primary:hover { background: #1e293b; }
  .banner-warn { padding: 10px 14px; border-radius: 6px; background: var(--amber-bg); border: 1px solid #fcd34d; color: #92400e; margin-bottom: 16px; font-size: 13px; }
  .kpi-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(175px, 1fr)); gap: 12px; margin-bottom: 18px; }
  .kpi { background: var(--surface); border: 1px solid var(--border); border-radius: 8px; padding: 12px 14px; }
  .kpi-label { font-size: 11px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--ink-faint); font-weight: 600; }
  .kpi-val { font-size: 24px; font-weight: 700; margin-top: 4px; font-variant-numeric: tabular-nums; }
  .kpi-sub { font-size: 11px; color: var(--ink-faint); margin-top: 2px; }
  .card { background: var(--surface); border: 1px solid var(--border); border-radius: 8px; padding: 16px 18px; margin-bottom: 18px; }
  .card-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 10px; margin-bottom: 12px; }
  .card-head h2 { margin: 0; font-size: 15px; font-weight: 700; }
  .card-sub { color: var(--ink-faint); font-size: 12px; }
  .legend { display: flex; flex-wrap: wrap; gap: 12px; font-size: 12px; color: var(--ink-muted); }
  .legend-item { display: inline-flex; align-items: center; gap: 6px; cursor: pointer; }
  .dot-swatch { width: 10px; height: 10px; border-radius: 50%; display: inline-block; }
  svg.scatter { width: 100%; height: 410px; display: block; background: #fcfcfd; border: 1px solid var(--border); border-radius: 6px; }
  .scatter-dot { cursor: pointer; }
  .scatter-dot:hover { stroke: var(--ink); stroke-width: 2; }
  .tooltip { position: fixed; pointer-events: none; z-index: 60; display: none; background: #0f172a; color: #f8fafc; padding: 10px 12px; border-radius: 6px; font-size: 12px; max-width: 340px; box-shadow: 0 8px 24px rgba(15,23,42,0.22); }
  .tooltip .tt-path { font-family: var(--mono); font-weight: 700; margin-bottom: 4px; word-break: break-all; }
  .tooltip .tt-row { display: flex; justify-content: space-between; gap: 16px; color: #cbd5e1; }
  .tooltip .tt-row strong { color: #fff; font-family: var(--mono); }
  .controls { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; margin-bottom: 12px; }
  .search-input { padding: 6px 10px; border: 1px solid var(--border-strong); border-radius: 6px; font-size: 13px; min-width: 230px; font-family: var(--mono); }
  .filter-pill { padding: 5px 10px; border-radius: 999px; border: 1px solid var(--border); background: var(--surface); color: var(--ink-muted); font-size: 12px; cursor: pointer; font-weight: 500; }
  .filter-pill.active { background: var(--ink); color: #fff; border-color: var(--ink); }
  .table-scroll { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: 13px; }
  th, td { padding: 8px 10px; text-align: left; border-bottom: 1px solid var(--border); vertical-align: middle; }
  th { font-size: 11px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--ink-faint); font-weight: 600; white-space: nowrap; }
  th.sortable { cursor: pointer; user-select: none; }
  th.sortable:hover { color: var(--ink); }
  th.right, td.right { text-align: right; }
  tbody tr.clickable { cursor: pointer; }
  tbody tr.clickable:hover { background: var(--surface-subtle); }
  .badge { display: inline-block; padding: 2px 7px; border-radius: 4px; font-size: 11px; font-weight: 600; font-family: var(--mono); white-space: nowrap; }
  .b-hot_potato, .b-unprotected_hot_potato, .b-boiling_over { background: var(--crimson-bg); color: var(--crimson); border: 1px solid #fecaca; }
  .b-covered_hot_potato, .b-early_warning { background: var(--amber-bg); color: var(--amber); border: 1px solid #fde68a; }
  .b-heating_up { background: var(--orange-bg); color: var(--orange); border: 1px solid #fed7aa; }
  .b-stable_complex { background: var(--blue-bg); color: var(--blue); border: 1px solid #bfdbfe; }
  .b-cooling_down { background: var(--green-bg); color: var(--green); border: 1px solid #bbf7d0; }
  .b-healthy, .b-chronic, .b-steady, .b-shape { background: var(--surface-subtle); color: var(--ink-faint); border: 1px solid var(--border); }
  .b-grav-critical { background: var(--crimson-bg); color: var(--crimson); border: 1px solid #fecaca; }
  .b-grav-high { background: var(--orange-bg); color: var(--orange); border: 1px solid #fed7aa; }
  .b-grav-medium { background: var(--amber-bg); color: var(--amber); border: 1px solid #fde68a; }
  .b-grav-low { background: var(--blue-bg); color: var(--blue); border: 1px solid #bfdbfe; }
  .spark-cell { display: inline-flex; align-items: center; gap: 6px; justify-content: flex-end; }
  .traj-chart { width: 100%; height: 150px; display: block; background: var(--bg); border: 1px solid var(--border); border-radius: 6px; margin-bottom: 12px; }
  .drawer-backdrop { position: fixed; inset: 0; background: rgba(15,23,42,0.35); z-index: 80; display: none; }
  .drawer-backdrop.open { display: block; }
  .drawer { position: fixed; top: 0; right: 0; bottom: 0; width: min(640px, 95vw); background: var(--surface); border-left: 1px solid var(--border); z-index: 90; transform: translateX(100%); transition: transform 0.16s ease-out; display: flex; flex-direction: column; overflow: hidden; }
  .drawer.open { transform: translateX(0); }
  .drawer-head { padding: 16px 20px; border-bottom: 1px solid var(--border); display: flex; align-items: flex-start; justify-content: space-between; gap: 12px; }
  .drawer-body { padding: 16px 20px 28px; overflow-y: auto; flex: 1; }
  .drawer-metrics { display: grid; grid-template-columns: repeat(auto-fit, minmax(115px, 1fr)); gap: 8px; margin-bottom: 16px; }
  .dm { background: var(--bg); border: 1px solid var(--border); border-radius: 6px; padding: 8px 10px; }
  .dm-l { font-size: 10px; text-transform: uppercase; color: var(--ink-faint); font-weight: 600; }
  .dm-v { font-size: 16px; font-weight: 700; font-family: var(--mono); margin-top: 2px; }
  .drawer-actions { display: flex; flex-wrap: wrap; gap: 8px; margin-bottom: 16px; }
  .drawer h3 { font-size: 12px; text-transform: uppercase; letter-spacing: 0.04em; color: var(--ink-faint); margin: 16px 0 8px; }
  .why-box { padding: 11px 14px; border-radius: 6px; border: 1px solid var(--border); background: var(--bg); margin-bottom: 14px; font-size: 13px; line-height: 1.5; }
  .why-box.tone-danger { background: var(--crimson-bg); border-color: #fecaca; color: #7f1d1d; }
  .why-box.tone-safe { background: var(--amber-bg); border-color: #fde68a; color: #78350f; }
  .why-box.tone-watch { background: var(--orange-bg); border-color: #fed7aa; color: #7c2d12; }
  .why-box.tone-skip { background: var(--blue-bg); border-color: #bfdbfe; color: #1e3a8a; }
  .why-box.tone-ok { background: var(--green-bg); border-color: #bbf7d0; color: #14532d; }
  .why-title { font-size: 11px; font-weight: 700; text-transform: uppercase; letter-spacing: 0.04em; margin-bottom: 3px; }
  .guide-strip { display: grid; grid-template-columns: repeat(auto-fit, minmax(240px, 1fr)); gap: 10px; margin-bottom: 18px; }
  .guide-item { background: var(--surface); border: 1px solid var(--border); border-radius: 8px; padding: 10px 13px; font-size: 12.5px; color: var(--ink-muted); }
  .guide-item strong { color: var(--ink); display: block; margin-bottom: 2px; font-size: 12px; }
  .empty { color: var(--ink-faint); font-style: italic; padding: 10px 0; }
</style>
</head>
<body>
<div class="wrap">
  <header>
    <div>
      <h1>Hot Potato Telemetry <span id="repo-name" class="mono" style="font-weight:500;color:var(--ink-muted)"></span></h1>
      <div class="meta-row" id="meta-row"></div>
    </div>
    <button class="btn" id="btn-download-json">Download JSON</button>
  </header>

  <div id="shallow-banner" class="banner-warn" style="display:none;">
    Shallow git clone detected. Re-run with <code>fetch-depth: 0</code> so temporal velocity reflects full history.
  </div>

  <section class="kpi-grid" id="kpi-grid"></section>

  <section class="guide-strip" aria-label="Why refactor hotspots">
    <div class="guide-item">
      <strong>Why refactor Hot Potatoes?</strong>
      Complex code that changes every week taxes every PR — slower reviews, deeper nesting, and compounding bugs. Simplifying it pays back on every future edit.
    </div>
    <div class="guide-item">
      <strong>Why leave Stable Complex alone?</strong>
      Messy code nobody touches isn't hurting velocity. Refactoring quiet, working files creates regression risk with little return.
    </div>
    <div class="guide-item">
      <strong>How to act on this report</strong>
      Refactor <b>Covered Hot</b> files directly (tests guard behavior). Wrap <b>Unprotected Hot</b> files in tests before splitting. Watch <b>Boiling Over</b> (ΔC &gt; 0) first.
    </div>
  </section>

  <section class="card">
    <div class="card-head">
      <div>
        <h2>Complexity &times; Velocity Quadrant Plot</h2>
        <div class="card-sub">X = normalized complexity &middot; Y = recency-weighted git velocity &middot; dot radius = SLOC &middot; click any dot for Function X-Ray</div>
      </div>
      <div class="legend" id="scatter-legend"></div>
    </div>
    <svg id="scatter-svg" class="scatter" viewBox="0 0 1000 410" preserveAspectRatio="xMidYMid meet"></svg>
  </section>

  <section class="card">
    <div class="card-head">
      <div>
        <h2>Module Health Table</h2>
        <div class="card-sub" id="table-count"></div>
      </div>
    </div>
    <div class="controls">
      <input type="search" id="search-box" class="search-input" placeholder="Filter by path..." />
      <div id="quadrant-filters" style="display:flex;flex-wrap:wrap;gap:6px;"></div>
    </div>
    <div class="table-scroll">
      <table>
        <thead>
          <tr>
            <th>File</th>
            <th>Quadrant</th>
            <th class="right sortable" data-sort="score">Score</th>
            <th class="right sortable" data-sort="coverage">Coverage</th>
            <th class="right sortable" data-sort="test_co">Test Δ</th>
            <th class="right sortable" data-sort="cognitive">Cog (Max)</th>
            <th class="right sortable" data-sort="traj">Trajectory (ΔC)</th>
            <th class="right sortable" data-sort="nesting">Max Nest</th>
            <th class="right sortable" data-sort="velocity">Velocity</th>
            <th class="right sortable" data-sort="sloc">SLOC</th>
          </tr>
        </thead>
        <tbody id="files-tbody"></tbody>
      </table>
    </div>
  </section>

  <section class="card" id="test-watch-card" style="display:none;">
    <div class="card-head">
      <div>
        <h2>Test Change &amp; Gravity Watch</h2>
        <div class="card-sub">Churning, frequently deleted, or solo-edited test files weighted by change evidence &amp; labeled by group gravity &mdash; purely additive tests stay quiet</div>
      </div>
    </div>
    <div class="controls">
      <div id="test-group-filters" style="display:flex;flex-wrap:wrap;gap:6px;"></div>
    </div>
    <div class="table-scroll">
      <table>
        <thead>
          <tr>
            <th>Test File</th>
            <th>Group</th>
            <th class="right">Score</th>
            <th class="right">Cmts</th>
            <th class="right">Deletion %</th>
            <th class="right">Solo Edits</th>
            <th class="right">Prod Fan-In</th>
            <th class="right">Cog / Nest</th>
            <th>Signal &amp; Why</th>
          </tr>
        </thead>
        <tbody id="test-hotspots-tbody"></tbody>
      </table>
    </div>
  </section>
</div>

<div class="tooltip" id="tooltip"></div>
<div class="drawer-backdrop" id="drawer-backdrop"></div>
<aside class="drawer" id="drawer" aria-hidden="true">
  <div class="drawer-head">
    <div>
      <div id="drawer-path" class="mono" style="font-weight:700;font-size:15px;word-break:break-all;"></div>
      <div id="drawer-badges" style="display:flex;flex-wrap:wrap;gap:6px;margin-top:6px;"></div>
    </div>
    <button class="btn" id="drawer-close">Close</button>
  </div>
  <div class="drawer-body" id="drawer-body"></div>
</aside>

<script id="hot-potato-data" type="application/json">__HOT_POTATO_JSON__</script>
<script>
(function () {
  const DATA = JSON.parse(document.getElementById("hot-potato-data").textContent);
  const QUAD_META = {
    hot_potato:             { label: "Hot Potato",      color: "#dc2626" },
    unprotected_hot_potato: { label: "Unprotected Hot", color: "#dc2626" },
    covered_hot_potato:     { label: "Covered Hot",     color: "#d97706" },
    heating_up:             { label: "Heating Up",      color: "#ea580c" },
    stable_complex:         { label: "Stable Complex",  color: "#2563eb" },
    healthy:                { label: "Healthy",         color: "#94a3b8" }
  };
  const TRAJ_META = {
    boiling_over:  { label: "Boiling Over", color: "#dc2626" },
    early_warning: { label: "Early Warn",   color: "#d97706" },
    cooling_down:  { label: "Cooling Down", color: "#15803d" },
    chronic:       { label: "Chronic",      color: "#64748b" },
    steady:        { label: "Steady",       color: "#94a3b8" }
  };

  const esc = s => String(s ?? "").replace(/[&<>"']/g, c => ({ "&":"&amp;","<":"&lt;",">":"&gt;","\"":"&quot;","'":"&#39;" }[c]));
  function copyText(text, btn) {
    const done = () => { const orig = btn.textContent; btn.textContent = "Copied!"; setTimeout(() => { btn.textContent = orig; }, 1400); };
    if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(text).then(done).catch(() => fallbackCopy(text, done));
    else fallbackCopy(text, done);
  }
  function fallbackCopy(text, cb) {
    const ta = document.createElement("textarea"); ta.value = text; document.body.appendChild(ta); ta.select();
    try { document.execCommand("copy"); } catch (_) {}
    document.body.removeChild(ta); cb();
  }
  function downloadJson(obj, filename) {
    const url = URL.createObjectURL(new Blob([JSON.stringify(obj, null, 2)], { type: "application/json" }));
    const a = document.createElement("a"); a.href = url; a.download = filename; a.click();
    setTimeout(() => URL.revokeObjectURL(url), 500);
  }

  document.getElementById("repo-name").textContent = DATA.meta.repo;
  document.getElementById("meta-row").innerHTML = [
    `<span class="pill">branch:${esc(DATA.meta.branch)}</span>`,
    `<span class="pill">commit:${esc(DATA.meta.commit)}</span>`,
    `<span class="pill">window:${esc(DATA.meta.window)} / hl:${esc(DATA.meta.half_life)}</span>`,
    `<span class="pill">commits:${DATA.meta.total_commits_analyzed}</span>`,
    `<span class="pill">${esc(DATA.meta.date)}</span>`
  ].join("");
  if (DATA.meta.is_shallow) document.getElementById("shallow-banner").style.display = "block";
  document.getElementById("btn-download-json").addEventListener("click", () => downloadJson(DATA, `hot-potato-${DATA.meta.repo}-${DATA.meta.date}.json`));

  const s = DATA.summary;
  const kpis = s.coverage_loaded ? [
    { label: "Unprotected Hot", val: s.quadrants.unprotected_hot_potato, color: s.quadrants.unprotected_hot_potato > 0 ? "var(--crimson)" : "var(--ink)", sub: "Complex + churning + low coverage" },
    { label: "Covered Hot", val: s.quadrants.covered_hot_potato, color: s.quadrants.covered_hot_potato > 0 ? "var(--amber)" : "var(--ink)", sub: "Well-tested — safe to refactor" },
    { label: "Boiling / Cooling", val: `${s.boiling_over} / ${s.cooling_down}`, color: s.boiling_over > 0 ? "var(--crimson)" : "var(--green)", sub: `${s.early_warnings} early warning(s) · ΔC/Δt` },
    { label: "Overall Coverage", val: s.overall_coverage_pct !== null ? `${s.overall_coverage_pct.toFixed(1)}%` : "n/a", color: "var(--ink)", sub: "Branch/line coverage overlay" },
    { label: "Files / SLOC", val: s.total_files, color: "var(--ink)", sub: `${s.total_sloc.toLocaleString()} total SLOC` }
  ] : [
    { label: "Hot Potatoes", val: s.quadrants.hot_potato, color: s.quadrants.hot_potato > 0 ? "var(--crimson)" : "var(--ink)", sub: "High complexity × high velocity" },
    { label: "Heating Up", val: s.quadrants.heating_up, color: "var(--orange)", sub: "Watch list before critical" },
    { label: "Boiling / Cooling", val: `${s.boiling_over} / ${s.cooling_down}`, color: s.boiling_over > 0 ? "var(--crimson)" : "var(--green)", sub: `${s.early_warnings} early warning(s) · ΔC/Δt` },
    { label: "Stable Complex", val: s.quadrants.stable_complex, color: "var(--blue)", sub: "Messy but quiet — leave alone" },
    { label: "Files / SLOC", val: s.total_files, color: "var(--ink)", sub: `${s.total_sloc.toLocaleString()} SLOC · pass --coverage for risk split` }
  ];
  document.getElementById("kpi-grid").innerHTML = kpis.map(k => `
    <div class="kpi">
      <div class="kpi-label">${esc(k.label)}</div>
      <div class="kpi-val" style="color:${k.color}">${esc(k.val)}</div>
      <div class="kpi-sub">${esc(k.sub)}</div>
    </div>
  `).join("");

  function renderSparklineSvg(series, traj) {
    if (!series || series.length < 2) return '<span style="color:var(--ink-faint)">—</span>';
    const w = 64, h = 20, pad = 2, vals = series.map(p => p.cognitive);
    const min = Math.min(...vals), max = Math.max(...vals), span = max - min;
    const pts = vals.map((v, i) => `${(pad + (i / (vals.length - 1)) * (w - 2 * pad)).toFixed(1)},${(span === 0 ? h / 2 : pad + (1 - (v - min) / span) * (h - 2 * pad)).toFixed(1)}`).join(" ");
    const color = (TRAJ_META[traj] || TRAJ_META.steady).color;
    const last = pts.split(" ").pop().split(",");
    return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" style="vertical-align:middle;"><polyline fill="none" stroke="${color}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" points="${pts}" /><circle cx="${last[0]}" cy="${last[1]}" r="2.2" fill="${color}" /></svg>`;
  }

  function renderTrajectoryChartSvg(series, traj) {
    if (!series || series.length < 2) return '<div class="empty">Single snapshot in window — no multi-commit trajectory yet.</div>';
    const W = 560, H = 150, pad = { l: 42, r: 18, t: 16, b: 28 }, pw = W - pad.l - pad.r, ph = H - pad.t - pad.b;
    const vals = series.map(p => p.cognitive), min = Math.min(...vals, 0), max = Math.max(...vals, 1), span = Math.max(1, max - min);
    const color = (TRAJ_META[traj] || TRAJ_META.steady).color;
    const coords = series.map((p, i) => ({ x: pad.l + (i / (series.length - 1)) * pw, y: pad.t + (1 - (p.cognitive - min) / span) * ph, p }));
    const poly = coords.map(c => `${c.x.toFixed(1)},${c.y.toFixed(1)}`).join(" ");
    const area = `${pad.l},${H - pad.b} ${poly} ${(pad.l + pw).toFixed(1)},${H - pad.b}`;
    let svg = `<svg class="traj-chart" viewBox="0 0 ${W} ${H}">`;
    svg += `<line x1="${pad.l}" y1="${pad.t}" x2="${W - pad.r}" y2="${pad.t}" stroke="#e2e8f0" stroke-dasharray="3,3" />`;
    svg += `<line x1="${pad.l}" y1="${H - pad.b}" x2="${W - pad.r}" y2="${H - pad.b}" stroke="#cbd5e1" />`;
    svg += `<text x="${pad.l - 6}" y="${pad.t + 4}" text-anchor="end" fill="#64748b" font-size="10" font-family="monospace">${max}</text>`;
    svg += `<text x="${pad.l - 6}" y="${H - pad.b + 3}" text-anchor="end" fill="#64748b" font-size="10" font-family="monospace">${min}</text>`;
    svg += `<polygon points="${area}" fill="${color}" fill-opacity="0.10" />`;
    svg += `<polyline fill="none" stroke="${color}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" points="${poly}" />`;
    for (const c of coords) {
      svg += `<circle cx="${c.x.toFixed(1)}" cy="${c.y.toFixed(1)}" r="3.5" fill="${color}" stroke="#fff" stroke-width="1.2"><title>${esc(c.p.date)} (${esc(c.p.commit)}): cog=${c.p.cognitive}, sloc=${c.p.sloc}</title></circle>`;
      svg += `<text x="${c.x.toFixed(1)}" y="${(c.y - 7).toFixed(1)}" text-anchor="middle" fill="#334155" font-size="10" font-family="monospace">${c.p.cognitive}</text>`;
    }
    svg += `<text x="${pad.l}" y="${H - 8}" text-anchor="start" fill="#64748b" font-size="10" font-family="monospace">${esc(series[0].date)} (${esc(series[0].commit)})</text>`;
    svg += `<text x="${W - pad.r}" y="${H - 8}" text-anchor="end" fill="#64748b" font-size="10" font-family="monospace">${esc(series[series.length - 1].date)} (${esc(series[series.length - 1].commit)})</text>`;
    return svg + `</svg>`;
  }

  let activeFilter = "all", searchQuery = "", sortKey = "score", sortDesc = true;
  const byPath = new Map(DATA.files.map(f => [f.path, f]));

  function renderLegend() {
    const keys = s.coverage_loaded
      ? ["unprotected_hot_potato", "covered_hot_potato", "heating_up", "stable_complex", "healthy"]
      : ["hot_potato", "heating_up", "stable_complex", "healthy"];
    const el = document.getElementById("scatter-legend");
    el.innerHTML = keys.map(k => {
      const m = QUAD_META[k];
      return `<span class="legend-item" data-q="${k}" style="opacity:${activeFilter === "all" || activeFilter === k ? 1 : 0.4}"><span class="dot-swatch" style="background:${m.color}"></span>${m.label}</span>`;
    }).join("");
    el.querySelectorAll(".legend-item").forEach(i => i.addEventListener("click", () => { activeFilter = activeFilter === i.dataset.q ? "all" : i.dataset.q; renderAll(); }));
  }

  function renderScatter() {
    const svg = document.getElementById("scatter-svg"), W = 1000, H = 410, pad = { l: 58, r: 24, t: 24, b: 44 };
    const pw = W - pad.l - pad.r, ph = H - pad.t - pad.b;
    const xOf = c => pad.l + c * pw, yOf = v => pad.t + (1 - v) * ph;
    const parts = [
      `<rect x="${xOf(0.5)}" y="${yOf(1)}" width="${pw * 0.5}" height="${ph * 0.5}" fill="#fef2f2" opacity="0.55" />`,
      `<rect x="${xOf(0.65)}" y="${yOf(0.25)}" width="${pw * 0.35}" height="${ph * 0.25}" fill="#eff6ff" opacity="0.7" />`
    ];
    for (let g = 0; g <= 4; g++) {
      const f = g / 4, x = xOf(f), y = yOf(f);
      parts.push(`<line x1="${x}" y1="${pad.t}" x2="${x}" y2="${H - pad.b}" stroke="#e2e8f0" stroke-dasharray="${g === 2 ? "4,4" : "none"}" />`);
      parts.push(`<line x1="${pad.l}" y1="${y}" x2="${W - pad.r}" y2="${y}" stroke="#e2e8f0" stroke-dasharray="${g === 2 ? "4,4" : "none"}" />`);
      parts.push(`<text x="${x}" y="${H - pad.b + 16}" text-anchor="middle" fill="#64748b" font-size="11" font-family="monospace">${Math.round(f * 100)}</text>`);
      parts.push(`<text x="${pad.l - 10}" y="${y + 4}" text-anchor="end" fill="#64748b" font-size="11" font-family="monospace">${Math.round(f * 100)}</text>`);
    }
    parts.push(`<text x="${W - pad.r - 8}" y="${pad.t + 16}" text-anchor="end" fill="#b91c1c" font-size="11" font-weight="700">HOT POTATOES (REFACTOR PRIORITY)</text>`);
    parts.push(`<text x="${W - pad.r - 8}" y="${H - pad.b - 10}" text-anchor="end" fill="#1d4ed8" font-size="11" font-weight="700">STABLE COMPLEX (LEAVE ALONE)</text>`);
    parts.push(`<text x="${pad.l + pw / 2}" y="${H - 8}" text-anchor="middle" fill="#334155" font-size="12" font-weight="600">Normalized Complexity &rarr;</text>`);
    parts.push(`<text x="16" y="${pad.t + ph / 2}" text-anchor="middle" fill="#334155" font-size="12" font-weight="600" transform="rotate(-90 16 ${pad.t + ph / 2})">Recency-Weighted Velocity &rarr;</text>`);

    for (const f of [...DATA.files].sort((a, b) => a.score - b.score)) {
      const q = f.quadrant;
      const matches = (activeFilter === "all" || activeFilter === q || activeFilter === f.trajectory)
        && (!searchQuery || f.path.toLowerCase().includes(searchQuery));
      const r = Math.max(4.5, Math.min(16, Math.sqrt(Math.max(1, f.sloc)) * 0.55));
      const color = (QUAD_META[q] || QUAD_META.healthy).color;
      parts.push(`<circle class="scatter-dot" data-path="${esc(f.path)}" cx="${xOf(f.complexity_norm).toFixed(1)}" cy="${yOf(f.velocity_norm).toFixed(1)}" r="${r.toFixed(1)}" fill="${color}" fill-opacity="${matches ? (q === "healthy" ? 0.55 : 0.88) : 0.12}" stroke="#fff" stroke-width="1" />`);
    }
    svg.innerHTML = parts.join("");

    const tooltip = document.getElementById("tooltip");
    const move = e => { tooltip.style.left = Math.max(8, Math.min(window.innerWidth - 360, e.clientX + 14)) + "px"; tooltip.style.top = Math.max(8, Math.min(window.innerHeight - 170, e.clientY + 14)) + "px"; };
    svg.querySelectorAll(".scatter-dot").forEach(dot => {
      dot.addEventListener("mouseenter", e => {
        const f = byPath.get(dot.dataset.path); if (!f) return;
        tooltip.innerHTML = `
          <div class="tt-path">${esc(f.path)}</div>
          <div class="tt-row"><span>Hotspot Score</span><strong>${f.score.toFixed(1)}</strong></div>
          <div class="tt-row"><span>Cognitive / Nest</span><strong>${f.cognitive} / d=${f.max_nesting}</strong></div>
          <div class="tt-row"><span>Trajectory (ΔC)</span><strong>${f.trajectory} (${f.complexity_delta >= 0 ? "+" : ""}${f.complexity_delta})</strong></div>
          <div class="tt-row"><span>Commits / Coverage</span><strong>${f.commits} / ${f.coverage ? f.coverage.percent.toFixed(0) + "%" : "n/a"}</strong></div>
        `;
        tooltip.style.display = "block"; move(e);
      });
      dot.addEventListener("mousemove", move);
      dot.addEventListener("mouseleave", () => { tooltip.style.display = "none"; });
      dot.addEventListener("click", () => { const f = byPath.get(dot.dataset.path); if (f) openDrawer(f); });
    });
  }

  const FILTER_DEFS = s.coverage_loaded
    ? [["all", "All"], ["unprotected_hot_potato", "Unprotected"], ["covered_hot_potato", "Covered Hot"], ["boiling_over", "Boiling Over"], ["early_warning", "Early Warn"], ["cooling_down", "Cooling Down"], ["heating_up", "Heating Up"], ["stable_complex", "Stable Complex"], ["healthy", "Healthy"]]
    : [["all", "All"], ["hot_potato", "Hot Potatoes"], ["boiling_over", "Boiling Over"], ["early_warning", "Early Warn"], ["cooling_down", "Cooling Down"], ["heating_up", "Heating Up"], ["stable_complex", "Stable Complex"], ["healthy", "Healthy"]];
  function renderFilters() {
    const wrap = document.getElementById("quadrant-filters");
    wrap.innerHTML = FILTER_DEFS.map(([k, l]) => `<button class="filter-pill ${activeFilter === k ? "active" : ""}" data-f="${k}">${l}</button>`).join("");
    wrap.querySelectorAll(".filter-pill").forEach(b => b.addEventListener("click", () => { activeFilter = b.dataset.f; renderAll(); }));
  }

  function sortVal(f, k) {
    switch (k) {
      case "score": return f.score;
      case "coverage": return f.coverage ? f.coverage.percent : -1;
      case "test_co": return f.commits > 0 ? f.test_co_change_ratio : -1;
      case "cognitive": return f.cognitive;
      case "traj": return f.complexity_velocity;
      case "nesting": return f.max_nesting;
      case "velocity": return f.velocity;
      case "sloc": return f.sloc;
      default: return f.score;
    }
  }

  function renderTable() {
    const rows = DATA.files.filter(f => {
      if (searchQuery && !f.path.toLowerCase().includes(searchQuery)) return false;
      if (["boiling_over", "early_warning", "cooling_down"].includes(activeFilter)) return f.trajectory === activeFilter;
      if (activeFilter !== "all" && f.quadrant !== activeFilter) return false;
      return true;
    }).sort((a, b) => sortDesc ? sortVal(b, sortKey) - sortVal(a, sortKey) : sortVal(a, sortKey) - sortVal(b, sortKey));

    document.getElementById("table-count").textContent = `Showing ${rows.length} of ${DATA.files.length} files — click any row for Function X-Ray`;
    const tbody = document.getElementById("files-tbody");
    tbody.innerHTML = rows.map(f => {
      const q = f.quadrant, qm = QUAD_META[q] || QUAD_META.healthy;
      const traj = f.trajectory, tm = TRAJ_META[traj] || TRAJ_META.steady;
      const dC = f.complexity_delta, dStr = (f.complexity_series || []).length >= 2 ? `${dC > 0 ? "+" : ""}${dC}` : "";
      const shapeTag = f.shape === "deeply_nested" ? `nested(d=${f.max_nesting})` : f.shape === "flat_dispatcher" ? `flat(d=${f.max_nesting})` : `d=${f.max_nesting}`;
      const testCoPct = f.commits > 0 ? Math.round((f.test_co_change_ratio || 0) * 100) : null;
      const testCoColor = (f.commits >= 3 && (f.test_co_change_commits || 0) === 0) ? "var(--crimson)" : testCoPct >= 60 ? "var(--green)" : "var(--ink-muted)";
      const testCoHtml = testCoPct !== null ? `<span style="color:${testCoColor};font-weight:${testCoPct === 0 && f.commits >= 3 ? 700 : 500}">${testCoPct}%</span> <span style="color:var(--ink-faint)">(${f.test_co_change_commits || 0}/${f.commits})</span>` : "—";
      return `
        <tr class="clickable" data-path="${esc(f.path)}">
          <td class="mono" style="font-size:12px;">${esc(f.path)}</td>
          <td><span class="badge b-${q}">${qm.label}</span></td>
          <td class="right num" style="font-weight:700;">${f.score.toFixed(1)}</td>
          <td class="right num">${f.coverage ? f.coverage.percent.toFixed(0) + "%" : "—"}</td>
          <td class="right num">${testCoHtml}</td>
          <td class="right num">${f.cognitive} <span style="color:var(--ink-faint)">(${f.max_fn_cognitive})</span></td>
          <td class="right"><span class="spark-cell">${renderSparklineSvg(f.complexity_series, traj)}<span class="num" style="font-size:11px;color:${tm.color};font-weight:600;">${dStr}</span></span></td>
          <td class="right"><span class="badge b-shape">${shapeTag}</span></td>
          <td class="right num">${f.velocity.toFixed(1)} <span style="color:var(--ink-faint)">(${f.commits})</span></td>
          <td class="right num">${f.sloc}</td>
        </tr>
      `;
    }).join("");
    tbody.querySelectorAll("tr.clickable").forEach(tr => tr.addEventListener("click", () => { const f = byPath.get(tr.dataset.path); if (f) openDrawer(f); }));
  }

  function whyRefactor(f) {
    const topFn = (f.functions || []).find(fn => fn.cognitive > 0);
    const fnLabel = topFn ? `${topFn.name} (L${topFn.start_line}-${topFn.end_line}, cog ${topFn.cognitive}, d=${topFn.max_nesting})` : null;
    const trend = f.trajectory === "boiling_over" ? `getting harder on recent edits (ΔC ${f.complexity_delta >= 0 ? "+" : ""}${f.complexity_delta})`
      : f.trajectory === "early_warning" ? `gaining complexity quickly (ΔC ${f.complexity_delta >= 0 ? "+" : ""}${f.complexity_delta})`
      : f.trajectory === "cooling_down" ? `trending down (ΔC ${f.complexity_delta}) as refactoring lands`
      : "with steady complexity";
    const covStr = f.coverage ? `${f.coverage.percent.toFixed(0)}% ${f.coverage.kind} coverage` : "no recorded test coverage";

    let title = "Why refactor?", tone = "tone-ok", text = "";
    if (f.quadrant === "unprotected_hot_potato") {
      title = "Why refactor — High payback, add tests first"; tone = "tone-danger";
      text = `Touched ${f.commits}× (${trend}), cognitive ${f.cognitive} (d=${f.max_nesting}), with ${covStr}. Every edit here risks silent regressions. ${fnLabel ? `Wrap ${fnLabel} in characterization tests before splitting it.` : "Add characterization tests before restructuring."}`;
    } else if (f.quadrant === "covered_hot_potato") {
      title = "Why investigate — High priority with file coverage"; tone = "tone-safe";
      text = `Touched ${f.commits}× (${trend}), cognitive ${f.cognitive} (d=${f.max_nesting}), with ${covStr}. ${fnLabel ? `Confirm existing test assertions exercise ${fnLabel}, then decompose nested branches.` : "Confirm existing test assertions cover the hot paths before restructuring."}`;
    } else if (f.quadrant === "hot_potato") {
      title = "Why refactor — Active maintenance tax"; tone = "tone-danger";
      text = `Touched ${f.commits}× (${trend}), cognitive ${f.cognitive} (d=${f.max_nesting}). ${fnLabel ? `Simplifying ${fnLabel} pays back on every future edit.` : "Simplifying this file pays back on every future edit."} Pass --coverage to check test safety first.`;
    } else if (f.quadrant === "heating_up") {
      title = "Why refactor — Catch it early"; tone = "tone-watch";
      text = `Not critical yet, but touched ${f.commits}× (${trend}, cognitive ${f.cognitive}). ${fnLabel ? `Cleaning up ${fnLabel} now is much cheaper than after it becomes a hot potato.` : "Cheaper to tighten now than after more branches pile on."}`;
    } else if (f.quadrant === "stable_complex") {
      title = "Why NOT refactor — Leave alone for now"; tone = "tone-skip";
      text = `High complexity (${f.cognitive}), but barely touched (${f.commits} commit${f.commits === 1 ? "" : "s"}). Rewriting quiet, working code adds risk without velocity payback.`;
    } else {
      title = "No refactoring needed"; tone = "tone-ok";
      text = `Manageable complexity (${f.cognitive}) and low churn (${f.commits} commit${f.commits === 1 ? "" : "s"}). Focus effort on the top-right quadrant instead.`;
    }
    if (f.shape === "flat_dispatcher" && f.quadrant !== "healthy") {
      text += " Note: mostly flat dispatch (low nesting), so it is easier to follow than deeply nested logic of the same score.";
    }
    if (f.commits >= 3 && (f.test_co_change_commits || 0) === 0) {
      text += ` Zero test files changed across all ${f.commits} commits — edits are landing without accompanying test updates.`;
    } else if (f.commits >= 3 && (f.test_co_change_ratio || 0) >= 0.6) {
      text += ` Tests co-changed in ${f.test_co_change_commits}/${f.commits} commits (${Math.round(f.test_co_change_ratio * 100)}%).`;
    }
    const topCoupled = (f.coupled_files || []).find(c => c.coupling_ratio >= 0.6);
    if (topCoupled) {
      text += ` Frequently changes with ${topCoupled.path} (${Math.round(topCoupled.coupling_ratio * 100)}% co-change) — consider clarifying the boundary between them.`;
    }
    return { title, tone, text };
  }

  function buildAgentBrief(f) {
    const why = whyRefactor(f);
    const topFns = (f.functions || []).slice(0, 5)
      .map(fn => `- \`${fn.name}\` (L${fn.start_line}-L${fn.end_line}): cog=${fn.cognitive}, cyc=${fn.cyclomatic}, nest=d${fn.max_nesting}, commits=${fn.commits}`).join("\n");
    const goal = f.quadrant === "stable_complex" || f.quadrant === "healthy"
      ? "No proactive refactoring recommended — leave alone unless you are already changing behavior here."
      : f.quadrant === "unprotected_hot_potato"
        ? "1. Add characterization tests around the top churning function first.\n2. Decompose deeply nested control flow into focused helpers.\n3. Verify complexity decreased with `hot-potato check` and keep behavior identical."
        : "1. Verify existing test assertions cover the top churning function.\n2. Extract focused helpers to reduce nesting depth.\n3. Verify complexity decreased with `hot-potato check` and keep all tests green.";
    return [
      `# Refactor Brief: \`${f.path}\``,
      `- **Why:** ${why.text}`,
      `- **Quadrant:** \`${f.quadrant}\` (Score **${f.score.toFixed(1)}**, Trajectory \`${f.trajectory}\` ΔC ${f.complexity_delta >= 0 ? "+" : ""}${f.complexity_delta})`,
      `- **Complexity:** cognitive ${f.cognitive} (max fn ${f.max_fn_cognitive}), max nesting d=${f.max_nesting} (${f.shape})`,
      `- **Velocity:** ${f.commits} commits (weighted ${f.velocity.toFixed(2)}), ${Math.round(f.bug_fix_ratio * 100)}% bug-fix, ${f.test_co_change_commits || 0}/${f.commits} commits updated tests (${Math.round((f.test_co_change_ratio || 0) * 100)}%)`,
      `- **Coverage:** ${f.coverage ? f.coverage.percent.toFixed(1) + "% (" + f.coverage.kind + ")" : "none"}`,
      topFns ? `\n## Top Functions\n${topFns}` : "",
      `\n## Goal\n${goal}`
    ].filter(Boolean).join("\n");
  }

  function openDrawer(f) {
    const q = f.quadrant, qm = QUAD_META[q] || QUAD_META.healthy;
    const traj = f.trajectory, tm = TRAJ_META[traj] || TRAJ_META.steady;
    const why = whyRefactor(f);
    document.getElementById("drawer-path").textContent = f.path;
    document.getElementById("drawer-badges").innerHTML = `
      <span class="badge b-${q}">${qm.label}</span>
      <span class="badge b-${traj}">${tm.label}</span>
      <span class="badge b-shape">${esc(f.language)}</span>
      <span class="badge b-shape">${esc(f.shape)} d=${f.max_nesting}</span>
    `;
    const fnsHtml = f.functions.length ? `
      <table><thead><tr><th>Function</th><th>Lines</th><th class="right">Cog</th><th class="right">Cyc</th><th class="right">Nest</th><th class="right">Cmts</th><th class="right">Score</th></tr></thead>
      <tbody>${f.functions.slice(0, 15).map(fn => `<tr><td class="mono" style="font-size:12px;">${esc(fn.name)}</td><td class="num" style="font-size:11px;color:var(--ink-faint);">L${fn.start_line}-${fn.end_line}</td><td class="right num" style="font-weight:700;">${fn.cognitive}</td><td class="right num">${fn.cyclomatic}</td><td class="right num">${fn.max_nesting}</td><td class="right num">${fn.commits}</td><td class="right num">${fn.score.toFixed(1)}</td></tr>`).join("")}</tbody></table>
    ` : '<div class="empty">No function breakdown available.</div>';
    const coupledTestsHtml = (f.coupled_tests || []).length
      ? `<ul style="padding-left:18px;margin:0;">${f.coupled_tests.map(c => `<li style="margin-bottom:4px;"><span class="mono" style="font-size:12px;">${esc(c.path)}</span> — ${Math.round(c.coupling_ratio * 100)}% co-change (${c.shared_commits} commit${c.shared_commits === 1 ? "" : "s"})</li>`).join("")}</ul>`
      : `<div class="empty">${f.commits > 0 ? "No test files changed alongside this file in the window." : "No commits in window."}</div>`;
    const coupledHtml = f.coupled_files.length ? `<ul style="padding-left:18px;margin:0;">${f.coupled_files.map(c => `<li style="margin-bottom:4px;"><span class="mono" style="font-size:12px;">${esc(c.path)}</span> — ${Math.round(c.coupling_ratio * 100)}% co-change (${c.shared_commits} commits)</li>`).join("")}</ul>` : '<div class="empty">No strongly coupled source files.</div>';
    const testCoPct = f.commits > 0 ? `${Math.round((f.test_co_change_ratio || 0) * 100)}% (${f.test_co_change_commits || 0}/${f.commits})` : "n/a";
    const testCoTone = (f.commits >= 3 && (f.test_co_change_commits || 0) === 0) ? "var(--crimson)" : "var(--ink)";

    document.getElementById("drawer-body").innerHTML = `
      <div class="why-box ${why.tone}">
        <div class="why-title">${esc(why.title)}</div>
        <div>${esc(why.text)}</div>
      </div>
      <div class="drawer-actions">
        <button class="btn btn-primary" id="btn-copy-brief">Copy Agent Refactor Brief</button>
        <button class="btn" id="btn-dl-file-json">Download File JSON</button>
      </div>
      <div class="drawer-metrics">
        <div class="dm"><div class="dm-l">Hotspot Score</div><div class="dm-v">${f.score.toFixed(1)}</div></div>
        <div class="dm"><div class="dm-l">ΔC / v_C (30d)</div><div class="dm-v" style="color:${tm.color}">${f.complexity_delta >= 0 ? "+" : ""}${f.complexity_delta} <span style="font-size:11px;">(${f.complexity_velocity.toFixed(1)})</span></div></div>
        <div class="dm"><div class="dm-l">Test Co-Change</div><div class="dm-v" style="color:${testCoTone};font-size:14px;">${testCoPct}</div></div>
        <div class="dm"><div class="dm-l">Coverage</div><div class="dm-v">${f.coverage ? f.coverage.percent.toFixed(1) + "%" : "n/a"}</div></div>
        <div class="dm"><div class="dm-l">Cognitive</div><div class="dm-v">${f.cognitive}</div></div>
        <div class="dm"><div class="dm-l">Max Nesting</div><div class="dm-v">d=${f.max_nesting}</div></div>
        <div class="dm"><div class="dm-l">Commits</div><div class="dm-v">${f.commits}</div></div>
        <div class="dm"><div class="dm-l">SLOC</div><div class="dm-v">${f.sloc}</div></div>
      </div>
      <h3>Complexity Trajectory Over Window</h3>
      ${renderTrajectoryChartSvg(f.complexity_series, traj)}
      <h3>Function X-Ray</h3>
      ${fnsHtml}
      <h3>Co-Changed Test Files</h3>
      ${coupledTestsHtml}
      <h3>Temporally Coupled Source Files</h3>
      ${coupledHtml}
    `;
    document.getElementById("btn-copy-brief").addEventListener("click", function () { copyText(buildAgentBrief(f), this); });
    document.getElementById("btn-dl-file-json").addEventListener("click", () => downloadJson(f, `hot-potato-${f.path.replace(/[^a-zA-Z0-9._-]/g, "_")}.json`));
    document.getElementById("drawer-backdrop").classList.add("open");
    document.getElementById("drawer").classList.add("open");
    document.getElementById("drawer").setAttribute("aria-hidden", "false");
  }

  const closeDrawer = () => { document.getElementById("drawer-backdrop").classList.remove("open"); document.getElementById("drawer").classList.remove("open"); document.getElementById("drawer").setAttribute("aria-hidden", "true"); };
  document.getElementById("drawer-close").addEventListener("click", closeDrawer);
  document.getElementById("drawer-backdrop").addEventListener("click", closeDrawer);
  document.addEventListener("keydown", e => { if (e.key === "Escape") closeDrawer(); });
  document.getElementById("search-box").addEventListener("input", e => { searchQuery = e.target.value.trim().toLowerCase(); renderScatter(); renderTable(); });
  document.querySelectorAll("th.sortable").forEach(th => th.addEventListener("click", () => { const k = th.dataset.sort; if (sortKey === k) sortDesc = !sortDesc; else { sortKey = k; sortDesc = true; } renderTable(); }));

  let activeTestGroup = "all";
  function renderTestWatch() {
    const tests = DATA.test_hotspots || [];
    const card = document.getElementById("test-watch-card");
    if (!tests.length) { card.style.display = "none"; return; }
    card.style.display = "block";
    const groups = ["all", ...Array.from(new Set(tests.map(t => t.group)))];
    const fw = document.getElementById("test-group-filters");
    fw.innerHTML = groups.map(g => `<button class="filter-pill ${activeTestGroup === g ? "active" : ""}" data-g="${esc(g)}">${g === "all" ? `All (${tests.length})` : esc(g)}</button>`).join("");
    fw.querySelectorAll(".filter-pill").forEach(b => b.addEventListener("click", () => { activeTestGroup = b.dataset.g; renderTestWatch(); }));

    const rows = tests.filter(t => activeTestGroup === "all" || t.group === activeTestGroup);
    document.getElementById("test-hotspots-tbody").innerHTML = rows.map(t => {
      const rwPct = Math.round((t.rewrite_ratio || 0) * 100);
      const rwColor = rwPct >= 35 ? "var(--crimson)" : rwPct >= 20 ? "var(--amber)" : "var(--ink-muted)";
      const soloColor = t.solo_commits >= 2 ? "var(--crimson)" : t.solo_commits > 0 ? "var(--amber)" : "var(--ink-muted)";
      return `
        <tr>
          <td class="mono" style="font-size:12px;">${esc(t.path)}</td>
          <td><span class="badge b-grav-${esc(t.gravity)}">${esc(t.group)} · ${esc(t.gravity)}</span></td>
          <td class="right num" style="font-weight:700;">${t.score.toFixed(1)}</td>
          <td class="right num">${t.commits}</td>
          <td class="right num" style="color:${rwColor};font-weight:${rwPct >= 35 ? 700 : 500};">${rwPct}%</td>
          <td class="right num" style="color:${soloColor};font-weight:${t.solo_commits >= 2 ? 700 : 500};">${t.solo_commits}/${t.commits}</td>
          <td class="right num">${t.coupled_prod_count}</td>
          <td class="right num">${t.cognitive} <span style="color:var(--ink-faint)">(d=${t.max_nesting})</span></td>
          <td style="font-size:12px;color:var(--ink-muted);max-width:360px;">${esc(t.verdict)}</td>
        </tr>
      `;
    }).join("");
  }

  function renderAll() { renderLegend(); renderFilters(); renderScatter(); renderTable(); renderTestWatch(); }
  renderAll();
})();
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{QuadrantCounts, SCHEMA_VERSION, ScanMeta, ScanSummary};

    #[test]
    fn test_html_embeds_valid_json() {
        let scan = ScanResult {
            schema_version: SCHEMA_VERSION,
            meta: ScanMeta {
                date: "2026-12-25".into(),
                generated_at: "2026-12-25T00:00:00Z".into(),
                repo: "demo".into(),
                commit: "abc1234".into(),
                branch: "main".into(),
                window: "180d".into(),
                half_life: "90d".into(),
                is_shallow: false,
                total_commits_analyzed: 0,
                skipped_bulk_commits: 0,
                downweighted_cleanup_commits: 0,
            },
            summary: ScanSummary {
                total_files: 0,
                total_sloc: 0,
                coverage_loaded: false,
                overall_coverage_pct: None,
                boiling_over: 0,
                early_warnings: 0,
                cooling_down: 0,
                flagged_tests: 0,
                quadrants: QuadrantCounts::default(),
            },
            files: Vec::new(),
            test_hotspots: Vec::new(),
        };
        let html = render_html_dashboard(&scan).unwrap();
        assert!(html.contains(r#"<script id="hot-potato-data" type="application/json">"#));
        assert!(html.contains(r#""schema_version":1"#));
        assert!(html.contains("Copy Agent Refactor Brief"));
    }
}
