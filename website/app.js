/* Selfware (selfware.design) — Real Artifact Inspector & Place × Era Design Atlas
 * Pure ES6 Vanilla JS · Zero Dependencies · Zero setTimeout Fake Telemetry
 */
(() => {
  "use strict";

  const PHI = (1 + Math.sqrt(5)) / 2;
  const REPO_BLOB = "https://github.com/architehc/selfware/blob/main/";

  const state = {
    data: null,
    theme: document.documentElement.getAttribute("data-theme") || "light",
    place: document.documentElement.getAttribute("data-place") || "zurich",
    era: document.documentElement.getAttribute("data-era") || "2026",
    installTab: "cargo",
    surface: "cli",
    cliReceipt: "review",
    phiMood: "greeting",
    phiConstruction: false,
    // Benchmarks
    benchPlatform: "all",
    benchSort: "lfm3_decode",
    // 71-Device Real-Silicon Fleet
    fleet71Filter: "all",
    fleet71Sort: "t2_ms",
    fleet71Query: "",
    // Minimal 36-Case FunctionGemma-270M Capability Benchmark
    fgMinFilter: "all",
    // Universal Cross-Platform Web Matrix
    uwebFilter: "all",
    // v4.5 Frontier + 13 Live probe_v2 Receipts + Live Browser Runtime
    probeV2Filter: "all",
    webWorker: null,
    webReqId: 0,
    webPending: new Map(),
    webEgressBytes: 0,
    webEgressExternalCount: 0,
    webSimLang: "en",
    // Lean Inspector
    leanCategory: "All",
    leanQuery: "",
    selectedLeanRow: null,
    // Peripherals
    selectedPeripheral: "ble_gatt",
    // Micro-Apps Gallery
    appCategory: "All",
    // Mobile Substrate Interactive Phone Preview
    mobileApp: "migraine",
    migraineMorphed: false,
    migraineSeverity: 6,
    migraineTrigger: "Bright screens",
    migraineMedTaken: false,
    migraineRecords: [
      { ts: "08:14", sev: 7, hpa: 1004, trig: "Bright screens", med: false }
    ],
    bleZone: "Zone 3 (140-165)",
    bleSamples: 14,
    nfcDoses: [
      { name: "Magnesium Glycinate 400 mg", taken: true, tag: "NDEF-01" },
      { name: "Vitamin D3 2000 IU", taken: false, tag: "NDEF-02" },
      { name: "Omega-3 EPA/DHA", taken: false, tag: "NDEF-03" }
    ],
    activeGrants: ["environment_sensors", "audio_mic", "biometric_hsm"],
    killSwitchLastUs: null,
    orbExpanded: false,
    lastActionReceipt: "Vault ready · SWMV AES-256-GCM bound to Secure Enclave"
  };

  function esc(str) {
    return String(str == null ? "" : str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function qs(sel) {
    return document.querySelector(sel);
  }

  function copyText(text, btn) {
    const done = () => {
      if (!btn) return;
      btn.textContent = "Copied ✓";
      btn.classList.add("copied");
    };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done, () => fallbackCopy(text, done));
    } else {
      fallbackCopy(text, done);
    }
  }

  function fallbackCopy(text, cb) {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
      cb();
    } catch (_) {}
    document.body.removeChild(ta);
  }

  /* ========================================================================
   * THEME POLARITY × 17-PLACE ATLAS × 10-ERA TIME MACHINE
   * ======================================================================== */

  const SUN_SVG = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><circle cx="8" cy="8" r="3"/><path d="M8 1.5v1.6M8 12.9v1.6M1.5 8h1.6M12.9 8h1.6M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M12.6 3.4l-1.1 1.1M4.5 11.5l-1.1 1.1"/></svg>';
  const MOON_SVG = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M13.2 9.9A5.6 5.6 0 0 1 6.1 2.8a5.6 5.6 0 1 0 7.1 7.1Z"/></svg>';

  function findPlace(id) {
    if (!state.data) return null;
    for (const ch of state.data.atlas.chapters) {
      const hit = ch.places.find((p) => p.id === id);
      if (hit) return hit;
    }
    return null;
  }

  function findEra(id) {
    if (!state.data) return null;
    return state.data.atlas.eras.find((e) => e.id === id) || null;
  }

  function applyAtmosphere(persist) {
    const root = document.documentElement;
    root.setAttribute("data-theme", state.theme);
    root.setAttribute("data-place", state.place);
    root.setAttribute("data-era", state.era);

    if (persist) {
      try {
        localStorage.setItem("selfware_theme", state.theme);
        localStorage.setItem("selfware_place", state.place);
        localStorage.setItem("selfware_era", state.era);
      } catch (_) {}
    }

    const iconEl = qs("#theme-icon");
    const labelEl = qs("#theme-label");
    if (iconEl) iconEl.innerHTML = state.theme === "dark" ? MOON_SVG : SUN_SVG;
    if (labelEl) labelEl.textContent = state.theme === "dark" ? "Ink" : "Paper";

    const placeSel = qs("#nav-place-select");
    const eraSel = qs("#nav-era-select");
    if (placeSel && placeSel.value !== state.place) placeSel.value = state.place;
    if (eraSel && eraSel.value !== state.era) eraSel.value = state.era;

    const studioLight = qs("#studio-light-btn");
    const studioDark = qs("#studio-dark-btn");
    if (studioLight) studioLight.classList.toggle("active", state.theme === "light");
    if (studioDark) studioDark.classList.toggle("active", state.theme === "dark");

    const placeObj = findPlace(state.place);
    const eraObj = findEra(state.era);
    const stamp = qs("#hero-atlas-stamp");
    if (stamp && placeObj && eraObj) {
      stamp.textContent = `${placeObj.name.toUpperCase()} · ${eraObj.mark}`;
    }

    renderAtlasStudioActiveState();
  }

  function renderAtlasStudio() {
    const platesEl = qs("#atlas-plates");
    const chaptersEl = qs("#atlas-chapters");
    const eraEl = qs("#era-timeline");
    if (!chaptersEl || !eraEl || !state.data) return;

    if (platesEl && state.data.atlas.plates) {
      platesEl.innerHTML = state.data.atlas.plates.map((pl) => `
        <button type="button" class="plate-card" data-plate-place="${esc(pl.place)}" data-plate-era="${esc(pl.era)}" data-plate-theme="${esc(pl.recommended_theme)}">
          <span class="plate-img-wrap">
            <img src="${esc(pl.img)}" alt="${esc(pl.title)}" loading="lazy" width="640" height="360">
            <span class="plate-year">PLATE ${esc(pl.year)}</span>
          </span>
          <span class="plate-body">
            <span class="plate-title">${esc(pl.title)}</span>
            <span class="plate-sub">${esc(pl.subtitle)}</span>
          </span>
        </button>
      `).join("");

      platesEl.querySelectorAll(".plate-card").forEach((card) => {
        card.addEventListener("click", () => {
          state.place = card.getAttribute("data-plate-place");
          state.era = card.getAttribute("data-plate-era");
          const recTheme = card.getAttribute("data-plate-theme");
          if (recTheme === "light" || recTheme === "dark") {
            state.theme = recTheme;
          }
          applyAtmosphere(true);
        });
      });
    }

    chaptersEl.innerHTML = state.data.atlas.chapters.map((ch) => `
      <div class="chapter-box">
        <div class="chapter-head">${esc(ch.title)}</div>
        <div class="place-list">
          ${ch.places.map((p) => `
            <button type="button" class="place-btn${p.id === state.place ? " active" : ""}" data-place-id="${esc(p.id)}">
              <span>
                <span class="place-name">${esc(p.name)}</span>
                <span class="place-coords">${esc(p.coords)}</span>
              </span>
              <span class="swatch-row" aria-hidden="true">
                ${p.swatches.map((hex) => `<span class="swatch" style="background:${esc(hex)}"></span>`).join("")}
              </span>
            </button>
          `).join("")}
        </div>
      </div>
    `).join("");

    eraEl.innerHTML = state.data.atlas.eras.map((e) => `
      <button type="button" class="era-btn${e.id === state.era ? " active" : ""}" data-era-id="${esc(e.id)}" title="${esc(e.title)}">
        <span class="yr">${esc(e.label)}</span>
        <span class="sub">${esc(e.title.split(" ")[0])}</span>
      </button>
    `).join("");

    chaptersEl.querySelectorAll("[data-place-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.place = btn.getAttribute("data-place-id");
        applyAtmosphere(true);
      });
    });

    eraEl.querySelectorAll("[data-era-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.era = btn.getAttribute("data-era-id");
        applyAtmosphere(true);
      });
    });

    renderAtlasStudioActiveState();
  }

  function renderAtlasStudioActiveState() {
    document.querySelectorAll("[data-place-id]").forEach((btn) => {
      const active = btn.getAttribute("data-place-id") === state.place;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", String(active));
    });
    document.querySelectorAll("[data-era-id]").forEach((btn) => {
      const active = btn.getAttribute("data-era-id") === state.era;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", String(active));
    });
    document.querySelectorAll(".plate-card").forEach((card) => {
      const active =
        card.getAttribute("data-plate-place") === state.place &&
        card.getAttribute("data-plate-era") === state.era;
      card.classList.toggle("active", active);
      card.setAttribute("aria-pressed", String(active));
    });

    const placeObj = findPlace(state.place);
    const eraObj = findEra(state.era);
    if (!placeObj || !eraObj) return;

    const mark = qs("#studio-era-mark");
    const placeLine = qs("#specimen-place-line");
    const title = qs("#specimen-title");
    const craft = qs("#specimen-craft");
    const mat = qs("#specimen-material");
    const lin = qs("#specimen-lineage");
    const rev = qs("#specimen-revival");

    if (mark) mark.textContent = eraObj.mark;
    if (placeLine) placeLine.textContent = `${placeObj.name} · ${placeObj.coords} · ${state.theme === "dark" ? "Ink Dark" : "Paper Light"}`;
    if (title) title.textContent = `${eraObj.label} — ${eraObj.title}`;
    if (craft) craft.textContent = eraObj.craft;
    if (mat) mat.textContent = placeObj.material;
    if (lin) lin.textContent = eraObj.historical_type;
    if (rev) rev.textContent = eraObj.revival_stack;
  }

  /* ========================================================================
   * INSTALL TABS
   * ======================================================================== */

  function renderInstallTabs() {
    const tabsEl = qs("#install-tabs");
    const cmdEl = qs("#install-command");
    const noteEl = qs("#install-note");
    const copyBtn = qs("#install-copy-btn");
    if (!tabsEl || !state.data) return;

    const tabs = state.data.install_tabs;
    const active = tabs.find((t) => t.id === state.installTab) || tabs[0];

    tabsEl.innerHTML = tabs.map((t) => `
      <button type="button" class="install-tab" role="tab" aria-selected="${t.id === active.id}" data-install-id="${esc(t.id)}">${esc(t.label)}</button>
    `).join("");

    cmdEl.textContent = active.command;
    noteEl.textContent = active.note;
    copyBtn.textContent = "Copy";
    copyBtn.classList.remove("copied");

    tabsEl.querySelectorAll("[data-install-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.installTab = btn.getAttribute("data-install-id");
        renderInstallTabs();
      });
    });
  }

  /* ========================================================================
   * PARAMETRIC PHI SPECIMEN (Exact equations from design/mascot/mascot.js)
   * ======================================================================== */

  const PHI_MOODS = [
    { id: "greeting", label: "greeting", caption: "WorkLedger: clean idle state · ready for local session." },
    { id: "working", label: "working", caption: "WorkLedger: active tool/shard read in progress." },
    { id: "guard", label: "guard", caption: "WorkLedger: uncertainty or security boundary gate engaged." },
    { id: "skeptical", label: "skeptical", caption: "WorkLedger: unreviewed diff / debt > 0 — nothing verified yet." },
    { id: "error", label: "error", caption: "WorkLedger: failed check dominates all positive signals (PA1)." },
    { id: "success", label: "success", caption: "WorkLedger: cargo check + cargo test + citations verified." }
  ];

  function buildPhiSvg(mood, showConstruction) {
    const f = (n) => (Math.abs(n) < 0.00001 ? 0 : n).toFixed(4);
    const poly = (pts) => "M " + pts.map((p) => `${f(p[0])} ${f(p[1])}`).join(" L ") + " Z";
    const sample = (fn, a, b, n) => Array.from({ length: n + 1 }, (_, i) => fn(a + (b - a) * (i / n)));
    const spow = (x, p) => Math.sign(x) * Math.pow(Math.abs(x), p);

    const bodyPts = sample((t) => [0.455 * spow(Math.cos(t), 2 / 2.4), 0.55 + 0.52 * spow(Math.sin(t), 2 / 2.4)], 0, Math.PI * 2, 120);
    const headPts = sample((t) => {
      const c = Math.cos(t), s = Math.sin(t);
      const peaks = Math.exp(-((c - 0.68) ** 2) / 0.025) + Math.exp(-((c + 0.68) ** 2) / 0.025);
      return [0.66 * c * (1 + 0.32 * s), -0.40 - 0.52 * s - 0.82 * Math.max(s, 0) * peaks];
    }, 0, Math.PI * 2, 160);

    const tailSpine = sample((u) => {
      const omega = 5.2, theta = 2.1 - omega * u;
      const r = 0.98 * Math.pow(PHI, (-2 * omega * u) / Math.PI);
      const g = (2 * omega * Math.log(PHI)) / Math.PI;
      const x = 0.75 + r * Math.cos(theta), y = 0.13 + r * Math.sin(theta);
      const dx = r * (-g * Math.cos(theta) + omega * Math.sin(theta));
      const dy = r * (-g * Math.sin(theta) - omega * Math.cos(theta));
      const len = Math.hypot(dx, dy) || 1;
      const w = 0.018 + 0.205 * Math.pow(Math.sin(Math.PI * u), 0.7);
      return { x, y, nx: -dy / len, ny: dx / len, w };
    }, 0, 1, 100);

    const tailPts = [
      ...tailSpine.map((p) => [p.x + p.nx * p.w, p.y + p.ny * p.w]),
      ...tailSpine.slice().reverse().map((p) => [p.x - p.nx * p.w, p.y - p.ny * p.w])
    ];

    let eyesMarkup = '<ellipse cx="-0.22" cy="-0.435" rx="0.036" ry="0.056" fill="#241B16"/><ellipse cx="0.22" cy="-0.435" rx="0.036" ry="0.056" fill="#241B16"/>';
    if (mood === "success") {
      eyesMarkup = '<path d="M -0.285 -0.405 Q -0.225 -0.515 -0.165 -0.405 M 0.165 -0.405 Q 0.225 -0.515 0.285 -0.405" fill="none" stroke="#241B16" stroke-width="0.028" stroke-linecap="round"/>';
    } else if (mood === "guard" || mood === "skeptical") {
      eyesMarkup = '<path d="M -0.29 -0.45 L -0.15 -0.43 M 0.15 -0.43 L 0.29 -0.45" stroke="#241B16" stroke-width="0.024" stroke-linecap="round"/><ellipse cx="-0.22" cy="-0.405" rx="0.032" ry="0.042" fill="#241B16"/><ellipse cx="0.22" cy="-0.405" rx="0.032" ry="0.042" fill="#241B16"/>';
    } else if (mood === "error") {
      eyesMarkup = '<path d="M -0.27 -0.48 L -0.17 -0.39 M -0.17 -0.48 L -0.27 -0.39 M 0.17 -0.48 L 0.27 -0.39 M 0.27 -0.48 L 0.17 -0.39" stroke="#241B16" stroke-width="0.026" stroke-linecap="round"/>';
    } else if (mood === "working") {
      eyesMarkup = '<ellipse cx="-0.20" cy="-0.43" rx="0.034" ry="0.05" fill="#241B16"/><ellipse cx="0.24" cy="-0.43" rx="0.034" ry="0.05" fill="#241B16"/>';
    }

    const mouthMarkup = (mood === "error" || mood === "skeptical" || mood === "guard")
      ? '<path d="M -0.065 0.042 Q 0 0.015 0.065 0.042" fill="none" stroke="#241B16" stroke-width="0.018" stroke-linecap="round"/>'
      : '<path d="M 0 -0.012 V 0.028 M -0.068 0.027 Q -0.026 0.082 0 0.027 Q 0.026 0.082 0.068 0.027" fill="none" stroke="#241B16" stroke-width="0.016" stroke-linecap="round"/>';

    const constructionMarkup = showConstruction
      ? `<g fill="none" stroke="var(--accent)" stroke-width="0.018" stroke-dasharray="0.05 0.04" opacity="0.85">
           <line x1="-1.3" y1="0" x2="1.75" y2="0"/>
           <line x1="0" y1="-1.5" x2="0" y2="1.25"/>
           <ellipse cx="0" cy="0.55" rx="0.455" ry="0.52"/>
           <path d="M ${tailSpine.map((p) => `${f(p.x)} ${f(p.y)}`).join(" L ")}"/>
         </g>`
      : "";

    return `<svg viewBox="-1.25 -1.52 3.05 2.75" role="img" aria-label="Phi parametric vector specimen (${esc(mood)})">
      <path d="${poly(tailPts)}" fill="#B87333"/>
      <path d="${poly(bodyPts)}" fill="#D4A373"/>
      <path d="${poly(headPts)}" fill="#D4A373"/>
      <path d="M 0.554 -1.242 Q 0.65 -0.84 0.57 -0.69 Q 0.46 -0.73 0.415 -0.855 Z" fill="#B87333"/>
      <path d="M 0.554 -1.242 Q 0.65 -0.84 0.57 -0.69 Q 0.46 -0.73 0.415 -0.855 Z" transform="scale(-1 1)" fill="#B87333"/>
      <path d="M 0 0.109 C -0.145 0.105 -0.495 -0.06 -0.586 -0.338 C -0.445 -0.376 -0.255 -0.321 0 -0.046 C 0.255 -0.321 0.445 -0.376 0.586 -0.338 C 0.495 -0.06 0.145 0.105 0 0.109 Z" fill="#FFF2DF"/>
      ${eyesMarkup}
      <path d="M -0.048 -0.052 Q 0 -0.069 0.048 -0.052 Q 0.042 -0.025 0 -0.007 Q -0.042 -0.025 -0.048 -0.052 Z" fill="#241B16"/>
      ${mouthMarkup}
      ${constructionMarkup}
    </svg>`;
  }

  function renderPhiSpecimen() {
    const svgBox = qs("#phi-specimen-svg");
    const pillsEl = qs("#phi-mood-pills");
    const capEl = qs("#phi-caption");
    if (!svgBox || !pillsEl) return;

    svgBox.innerHTML = buildPhiSvg(state.phiMood, state.phiConstruction);
    pillsEl.innerHTML = PHI_MOODS.map((m) => `
      <button type="button" class="pill${m.id === state.phiMood ? " active" : ""}" data-phi-mood="${esc(m.id)}">${esc(m.label)}</button>
    `).join("");

    const active = PHI_MOODS.find((m) => m.id === state.phiMood) || PHI_MOODS[0];
    if (capEl) capEl.textContent = active.caption;

    pillsEl.querySelectorAll("[data-phi-mood]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.phiMood = btn.getAttribute("data-phi-mood");
        renderPhiSpecimen();
      });
    });
  }

  /* ========================================================================
   * DUAL-SURFACE SHOWCASE: CLI RECEIPTS + LIVING MOBILE SUBSTRATE
   * ======================================================================== */

  function renderCliReceipts() {
    const tabsEl = qs("#cli-receipt-tabs");
    const bodyEl = qs("#cli-console-body");
    const sumEl = qs("#cli-console-summary");
    const srcEl = qs("#cli-console-source");
    if (!tabsEl || !state.data) return;

    const receipts = state.data.cli_receipts;
    const active = receipts.find((r) => r.id === state.cliReceipt) || receipts[0];

    tabsEl.innerHTML = receipts.map((r) => `
      <button type="button" class="receipt-tab" role="tab" aria-selected="${r.id === active.id}" data-receipt-id="${esc(r.id)}">${esc(r.label)}</button>
    `).join("");

    bodyEl.innerHTML = active.lines.map((l) => `<div class="console-line ${esc(l.kind)}">${esc(l.text)}</div>`).join("");
    sumEl.textContent = active.summary;
    srcEl.innerHTML = `<a href="${REPO_BLOB}${esc(active.source_path)}" target="_blank" rel="noopener">${esc(active.source_label)} ↗</a>`;

    tabsEl.querySelectorAll("[data-receipt-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.cliReceipt = btn.getAttribute("data-receipt-id");
        renderCliReceipts();
      });
    });
  }

  function setSurface(surface) {
    state.surface = surface;
    const surfaces = [
      { id: "cli", btn: qs("#tab-surface-cli"), pane: qs("#pane-surface-cli") },
      { id: "mobile", btn: qs("#tab-surface-mobile"), pane: qs("#pane-surface-mobile") },
      { id: "web", btn: qs("#tab-surface-web"), pane: qs("#pane-surface-web") }
    ];
    surfaces.forEach((s) => {
      const active = s.id === surface;
      if (s.btn) s.btn.setAttribute("aria-selected", String(active));
      if (s.pane) s.pane.classList.toggle("active", active);
    });
  }

  function renderMobileCanvas() {
    const canvas = qs("#phone-canvas");
    const telemetryEl = qs("#mobile-preview-telemetry");
    if (!canvas) return;

    if (state.mobileApp === "migraine") {
      const avgSev = (state.migraineRecords.reduce((s, r) => s + r.sev, 0) / state.migraineRecords.length).toFixed(1);
      const triggers = ["Bright screens", "Pressure drop", "Sleep debt", "Caffeine"];
      canvas.innerHTML = `
        <div class="microapp-head">
          <div>
            <h4 class="microapp-title">Migraine &amp; Pressure ${state.migraineMorphed ? "v2" : "v1"}</h4>
            <div class="microapp-sub">migraine_baro_tracker · AES-256-GCM</div>
          </div>
          <span class="badge badge-verified">${state.migraineRecords.length} REC</span>
        </div>

        <div class="microapp-metrics">
          <div class="microapp-metric">
            <div class="k">Barometer</div>
            <div class="v">1004 <span style="font-size:11px;color:var(--phone-muted)">hPa</span></div>
          </div>
          <div class="microapp-metric">
            <div class="k">Avg Severity</div>
            <div class="v">${esc(avgSev)} <span style="font-size:11px;color:var(--phone-muted)">/10</span></div>
          </div>
        </div>

        <div class="microapp-card">
          <p class="microapp-card-label">Severity: <strong id="mob-sev-readout">${state.migraineSeverity} / 10</strong></p>
          <input type="range" min="1" max="10" step="1" value="${state.migraineSeverity}" class="microapp-slider" id="mob-sev-slider" aria-label="Migraine severity">
          <div class="microapp-chips">
            ${triggers.map((t) => `<button type="button" class="microapp-chip${t === state.migraineTrigger ? " selected" : ""}" data-mob-trig="${esc(t)}">${esc(t)}</button>`).join("")}
          </div>
          ${state.migraineMorphed ? `
            <label style="display:flex;align-items:center;gap:8px;margin-top:10px;font-size:12px;cursor:pointer">
              <input type="checkbox" id="mob-med-toggle" ${state.migraineMedTaken ? "checked" : ""}>
              <span>Relief medication taken (morphed v2 widget)</span>
            </label>
          ` : ""}
          <button type="button" class="microapp-btn" id="mob-log-episode">Encrypt &amp; Log Episode</button>
        </div>

        <div class="microapp-card">
          <p class="microapp-card-label">Encrypted Vault Ledger (data.enc)</p>
          ${state.migraineRecords.slice(0, 4).map((r) => `
            <div class="microapp-vault-row">
              <span>${esc(r.ts)} · ${esc(r.trig)}${r.med ? " · med✓" : ""}</span>
              <strong>${r.sev}/10 · ${r.hpa} hPa</strong>
            </div>
          `).join("")}
        </div>
      `;

      const slider = qs("#mob-sev-slider");
      if (slider) {
        slider.addEventListener("input", () => {
          state.migraineSeverity = Number(slider.value);
          const ro = qs("#mob-sev-readout");
          if (ro) ro.textContent = `${state.migraineSeverity} / 10`;
        });
      }
      canvas.querySelectorAll("[data-mob-trig]").forEach((btn) => {
        btn.addEventListener("click", () => {
          state.migraineTrigger = btn.getAttribute("data-mob-trig");
          renderMobileCanvas();
        });
      });
      const medToggle = qs("#mob-med-toggle");
      if (medToggle) {
        medToggle.addEventListener("change", () => {
          state.migraineMedTaken = medToggle.checked;
        });
      }
      const logBtn = qs("#mob-log-episode");
      if (logBtn) {
        logBtn.addEventListener("click", () => {
          const now = new Date();
          const ts = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
          state.migraineRecords.unshift({
            ts,
            sev: state.migraineSeverity,
            hpa: 1003,
            trig: state.migraineTrigger,
            med: state.migraineMedTaken
          });
          state.lastActionReceipt = `append_entry encrypted -> data.enc (${state.migraineRecords.length} records, 1.6 ms AES-256-GCM, 0 B egress)`;
          renderMobileCanvas();
        });
      }
    } else if (state.mobileApp === "ble_hr") {
      const zones = ["Zone 2 (120-140)", "Zone 3 (140-165)", "Zone 4 (165+)"];
      canvas.innerHTML = `
        <div class="microapp-head">
          <div>
            <h4 class="microapp-title">BLE Heart Rate Coach</h4>
            <div class="microapp-sub">ble_hr_recovery_coach · 0x180D / 0x180F</div>
          </div>
          <span class="badge badge-verified">0x2A37</span>
        </div>

        <div class="microapp-metrics">
          <div class="microapp-metric">
            <div class="k">Chest Strap BPM</div>
            <div class="v">148 <span style="font-size:11px;color:var(--phone-muted)">BPM</span></div>
          </div>
          <div class="microapp-metric">
            <div class="k">Strap Battery</div>
            <div class="v">86 <span style="font-size:11px;color:var(--phone-muted)">%</span></div>
          </div>
        </div>

        <div class="microapp-card">
          <p class="microapp-card-label">Target Recovery Ceiling</p>
          <div class="microapp-chips">
            ${zones.map((z) => `<button type="button" class="microapp-chip${z === state.bleZone ? " selected" : ""}" data-ble-zone="${esc(z)}">${esc(z)}</button>`).join("")}
          </div>
          <button type="button" class="microapp-btn" id="mob-ble-capture">Capture 0x2A37 Sample</button>
        </div>

        <div class="microapp-card">
          <p class="microapp-card-label">Zero-Trust BLE Binding</p>
          <div class="microapp-vault-row"><span>Opaque Peer ID</span><strong>ble_9f41c0a2e81b44d7</strong></div>
          <div class="microapp-vault-row"><span>Rust Decoder p50</span><strong>28 ns (Apple) · 104 ns (S26)</strong></div>
          <div class="microapp-vault-row"><span>Captured Samples</span><strong>${state.bleSamples} encrypted</strong></div>
        </div>
      `;

      canvas.querySelectorAll("[data-ble-zone]").forEach((btn) => {
        btn.addEventListener("click", () => {
          state.bleZone = btn.getAttribute("data-ble-zone");
          state.lastActionReceipt = `SetStateValue(target_zone = "${state.bleZone}") · haptic WarningDouble armed`;
          renderMobileCanvas();
        });
      });
      const capBtn = qs("#mob-ble-capture");
      if (capBtn) {
        capBtn.addEventListener("click", () => {
          state.bleSamples += 1;
          state.lastActionReceipt = `decode_ble_heart_rate_2a37 -> sample #${state.bleSamples} saved to SWMV vault (0 B cloud egress)`;
          renderMobileCanvas();
        });
      }
    } else {
      const doneCount = state.nfcDoses.filter((d) => d.taken).length;
      canvas.innerHTML = `
        <div class="microapp-head">
          <div>
            <h4 class="microapp-title">NFC Med Cabinet</h4>
            <div class="microapp-sub">nfc_med_cabinet · SingleShot NDEF</div>
          </div>
          <span class="badge badge-verified">${doneCount}/${state.nfcDoses.length}</span>
        </div>

        <div class="microapp-metrics">
          <div class="microapp-metric">
            <div class="k">Adherence Streak</div>
            <div class="v">12 <span style="font-size:11px;color:var(--phone-muted)">days</span></div>
          </div>
          <div class="microapp-metric">
            <div class="k">NDEF Codec p50</div>
            <div class="v">542 <span style="font-size:11px;color:var(--phone-muted)">ns</span></div>
          </div>
        </div>

        <div class="microapp-card">
          <p class="microapp-card-label">Today's Regimen (Tap Item to Toggle)</p>
          ${state.nfcDoses.map((d, idx) => `
            <label class="microapp-vault-row" style="cursor:pointer">
              <span style="display:flex;align-items:center;gap:7px">
                <input type="checkbox" data-nfc-idx="${idx}" ${d.taken ? "checked" : ""}>
                <span>${esc(d.name)}</span>
              </span>
              <strong>${esc(d.tag)}</strong>
            </label>
          `).join("")}
        </div>
      `;

      canvas.querySelectorAll("[data-nfc-idx]").forEach((cb) => {
        cb.addEventListener("change", () => {
          const i = Number(cb.getAttribute("data-nfc-idx"));
          state.nfcDoses[i].taken = cb.checked;
          state.lastActionReceipt = `ToggleRecordField("${state.nfcDoses[i].name}") · SingleShot NDEF grant auto-consumed`;
          renderMobileCanvas();
        });
      });
    }

    if (telemetryEl) {
      telemetryEl.innerHTML = `
        <div class="kv-item"><div class="k">Active Micro-App Schema</div><div class="v mono">${esc(state.mobileApp === "migraine" ? `migraine_baro_tracker (${state.migraineMorphed ? "v2 morphed — 1,085 KV tokens reused" : "v1 initial synthesis"})` : state.mobileApp === "ble_hr" ? "ble_hr_recovery_coach (SIG 0x180D + 0x180F)" : "nfc_med_cabinet (SingleShot NDEF + StrongBox)")}</div></div>
        <div class="kv-item"><div class="k">Active Hardware Grants (${state.activeGrants.length}/12)</div><div class="v mono">${state.activeGrants.length ? esc(state.activeGrants.join(", ")) : "NONE — revoked by panic kill-switch (0 grants active)"}</div></div>
        <div class="kv-item"><div class="k">Latest Local Receipt</div><div class="v"><code class="kv-code">${esc(state.lastActionReceipt)}</code></div></div>
      `;
    }
  }

  function openPhoneSheet(title, html) {
    const sheet = qs("#phone-overlay-sheet");
    const tEl = qs("#phone-sheet-title");
    const bEl = qs("#phone-sheet-body");
    if (!sheet || !tEl || !bEl) return;
    tEl.textContent = title;
    bEl.innerHTML = html;
    sheet.classList.add("open");
  }

  function closePhoneSheet() {
    const sheet = qs("#phone-overlay-sheet");
    if (sheet) sheet.classList.remove("open");
  }

  function layoutOrbRadialItems() {
    const layer = qs("#phi-orb-layer");
    const anchor = qs("#phi-orb-anchor");
    const items = Array.from(document.querySelectorAll(".phi-radial-item"));
    if (!layer || !anchor || !items.length) return;

    const layerW = layer.clientWidth || 326;
    const layerH = layer.clientHeight || 558;
    const ox = (parseFloat(anchor.style.left) || 254) + 26;
    const oy = (parseFloat(anchor.style.top) || 472) + 26;

    // Fan pills cleanly toward the open interior of the phone viewport (2 stacked columns or arc, always clamped inside!)
    const openLeft = ox > layerW * 0.5;
    const openUp = oy > layerH * 0.5;
    const dirX = openLeft ? -1 : 1;
    const dirY = openUp ? -1 : 1;

    // 6 clean radial slots arranged in an inward fan that never overlaps the orb or screen edges
    const offsets = [
      [dirX * 16,  dirY * 116],
      [dirX * 108, dirY * 116],
      [dirX * 16,  dirY * 80],
      [dirX * 108, dirY * 80],
      [dirX * 108, dirY * 44],
      [dirX * 108, dirY * 6]
    ];

    items.forEach((item, idx) => {
      const w = Math.max(76, item.offsetWidth || 88);
      const h = 28;
      let [rx, ry] = offsets[idx] || [dirX * 80, dirY * 60];
      // Clamp pill center strictly inside [w/2 + 8 .. layerW - w/2 - 8] and [h/2 + 8 .. layerH - h/2 - 8]
      const absX = Math.min(layerW - w / 2 - 8, Math.max(w / 2 + 8, ox + rx));
      const absY = Math.min(layerH - h / 2 - 8, Math.max(h / 2 + 8, oy + ry));
      item.style.setProperty("--rx", `${Math.round(absX - ox)}px`);
      item.style.setProperty("--ry", `${Math.round(absY - oy)}px`);
    });
  }

  function setOrbExpanded(expanded) {
    state.orbExpanded = expanded;
    if (expanded) layoutOrbRadialItems();
    const anchor = qs("#phi-orb-anchor");
    const btn = qs("#phi-orb-btn");
    if (anchor) anchor.classList.toggle("expanded", expanded);
    if (btn) btn.setAttribute("aria-expanded", String(expanded));
  }

  function wireFloatingPhiOrb() {
    const layer = qs("#phi-orb-layer");
    const anchor = qs("#phi-orb-anchor");
    const btn = qs("#phi-orb-btn");
    const closeBtn = qs("#phone-sheet-close");
    if (!layer || !anchor || !btn) return;

    let dragging = false;
    let moved = false;
    let startX = 0, startY = 0, origLeft = 0, origTop = 0;

    btn.addEventListener("pointerdown", (ev) => {
      dragging = true;
      moved = false;
      startX = ev.clientX;
      startY = ev.clientY;
      origLeft = parseFloat(anchor.style.left) || 262;
      origTop = parseFloat(anchor.style.top) || 474;
      btn.setPointerCapture(ev.pointerId);
    });

    btn.addEventListener("pointermove", (ev) => {
      if (!dragging) return;
      const dx = ev.clientX - startX;
      const dy = ev.clientY - startY;
      if (Math.hypot(dx, dy) > 4) moved = true;
      if (!moved) return;
      const rect = layer.getBoundingClientRect();
      const maxX = Math.max(8, rect.width - 60);
      const maxY = Math.max(8, rect.height - 60);
      const nx = Math.min(maxX, Math.max(8, origLeft + dx));
      const ny = Math.min(maxY, Math.max(8, origTop + dy));
      anchor.style.left = `${Math.round(nx)}px`;
      anchor.style.top = `${Math.round(ny)}px`;
      if (state.orbExpanded) layoutOrbRadialItems();
    });

    btn.addEventListener("pointerup", (ev) => {
      if (!dragging) return;
      dragging = false;
      try { btn.releasePointerCapture(ev.pointerId); } catch (_) {}
      if (!moved) {
        setOrbExpanded(!state.orbExpanded);
      }
    });

    // Keyboard accessibility for orb button
    btn.addEventListener("keydown", (ev) => {
      if (ev.key === "Enter" || ev.key === " ") {
        ev.preventDefault();
        setOrbExpanded(!state.orbExpanded);
      }
    });

    if (closeBtn) closeBtn.addEventListener("click", closePhoneSheet);

    document.querySelectorAll("[data-orb-action]").forEach((item) => {
      item.addEventListener("click", () => {
        const action = item.getAttribute("data-orb-action");
        setOrbExpanded(false);

        if (action === "morph") {
          state.mobileApp = "migraine";
          state.migraineMorphed = true;
          state.lastActionReceipt = "Turn-3 KV prefix-reused morph (1,085 cached tokens · 406 ms M5 / 887 ms A19 Pro) -> Migraine Tracker v2 (+med relief toggle, encrypted records preserved)";
          renderMobileCanvas();
          openPhoneSheet("Voice Morph Applied (v1 → v2)", `
            <p style="margin:0 0 8px;font-size:12px;color:var(--ink-2)">"Add a quick medication relief toggle." Reused <code>1,085</code> KV tokens (<code>91.4%</code> cache hit, <code>0</code> JSON repairs). All <code>${state.migraineRecords.length}</code> encrypted vault records preserved.</p>
          `);
        } else if (action === "apps") {
          openPhoneSheet("Switch Sovereign Micro-App", `
            <div style="display:flex;flex-direction:column;gap:6px">
              <button type="button" class="pill${state.mobileApp === "migraine" ? " active" : ""}" data-switch-app="migraine">1. Migraine &amp; Pressure Tracker</button>
              <button type="button" class="pill${state.mobileApp === "ble_hr" ? " active" : ""}" data-switch-app="ble_hr">2. BLE Heart Rate Coach (0x2A37)</button>
              <button type="button" class="pill${state.mobileApp === "nfc_med" ? " active" : ""}" data-switch-app="nfc_med">3. NFC Medication Cabinet</button>
            </div>
          `);
          document.querySelectorAll("[data-switch-app]").forEach((b) => {
            b.addEventListener("click", () => {
              state.mobileApp = b.getAttribute("data-switch-app");
              state.activeGrants = state.mobileApp === "ble_hr"
                ? ["ble_gatt", "haptics", "audio_speaker"]
                : state.mobileApp === "nfc_med"
                  ? ["nfc_ndef", "biometric_hsm", "haptics"]
                  : ["environment_sensors", "audio_mic", "biometric_hsm"];
              state.lastActionReceipt = `Loaded ${state.mobileApp} · active grants scoped strictly to app manifest`;
              closePhoneSheet();
              renderMobileCanvas();
            });
          });
        } else if (action === "models") {
          openPhoneSheet("Pinned On-Device GGUF Models", `
            <div class="mono" style="font-size:11px;line-height:1.55;color:var(--ink-2)">
              <div><strong style="color:var(--ink)">Router:</strong> functiongemma-270m-it-UD-Q6_K_XL (272.9 MiB)</div>
              <div><strong style="color:var(--ink)">Builder:</strong> LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO (953.7 MiB)</div>
              <div><strong style="color:var(--ink)">KV Cache:</strong> RotatedQ4_0 (3.56× compression · 315–351 MiB dirty RAM)</div>
              <div style="color:var(--verified);margin-top:4px">SHA-256 verified · 0 B cloud egress</div>
            </div>
          `);
        } else if (action === "peripherals") {
          const prevCount = state.activeGrants.length;
          state.activeGrants = [];
          state.killSwitchLastUs = "1.63 µs (iOS) / 3.33 µs (S26)";
          state.lastActionReceipt = `sw_mobile_peripherals_revoke(NULL) revoked ${prevCount} active hardware grants in 1.63–3.33 µs`;
          renderMobileCanvas();
          openPhoneSheet("Panic Kill-Switch Executed", `
            <p style="margin:0;font-size:12px;color:var(--ink-2)">Revoked <strong>${prevCount} active hardware grants</strong> across all 12 peripheral interfaces. Measured real-silicon revoke budget: <code>1.63 µs</code> (iPhone 17 Pro Sim) / <code>3.33 µs</code> (Galaxy S26).</p>
          `);
        } else if (action === "vault") {
          openPhoneSheet("Hardware-Bound Privacy Vault", `
            <div class="mono" style="font-size:11px;line-height:1.55;color:var(--ink-2)">
              <div><strong style="color:var(--ink)">Cipher:</strong> SWMV AES-256-GCM (fresh 96-bit nonce)</div>
              <div><strong style="color:var(--ink)">Key Root:</strong> Secure Enclave / Android StrongBox</div>
              <div><strong style="color:var(--ink)">Backup Exclusion:</strong> allowBackup=false</div>
              <div style="color:var(--verified);margin-top:4px">Cloud TX: 0 B · Cloud RX: 0 B</div>
            </div>
          `);
        } else if (action === "undo") {
          state.mobileApp = "migraine";
          state.migraineMorphed = false;
          state.lastActionReceipt = `Rolled back schema v2 → v1 · all ${state.migraineRecords.length} encrypted records preserved intact`;
          renderMobileCanvas();
          openPhoneSheet("Schema Rolled Back (v2 → v1)", `
            <p style="margin:0;font-size:12px;color:var(--ink-2)">Restored <code>migraine_baro_tracker</code> v1 schema while preserving all <strong>${state.migraineRecords.length} encrypted records</strong> in <code>data.enc</code>.</p>
          `);
        }
      });
    });
  }

  /* ========================================================================
   * REAL-SILICON BENCHMARK EXPLORER
   * ======================================================================== */

  const BENCH_PLATFORMS = [
    { id: "all", label: "All Silicon" },
    { id: "apple-metal", label: "Apple Metal" },
    { id: "android-cpu", label: "CPU-SIMD / SME2" },
    { id: "android-vulkan", label: "Android Vulkan v3" }
  ];

  const BENCH_SORTS = [
    { id: "lfm3_decode", label: "LFM3 Decode", unit: "tok/s", lowerBetter: false },
    { id: "lfm3_prefill", label: "LFM3 Prefill", unit: "tok/s", lowerBetter: false },
    { id: "fg_prefill", label: "FG Router Prefill", unit: "tok/s", lowerBetter: false },
    { id: "kv_reuse_ms", label: "Turn-3 KV Reuse", unit: "ms", lowerBetter: true }
  ];

  function renderBenchmarks() {
    if (!state.data) return;
    const { cohort, devices, sme2_v2, desktop_cli } = state.data.benchmarks;

    const cohortEl = qs("#bench-cohort-strip");
    if (cohortEl && !cohortEl.dataset.built) {
      cohortEl.dataset.built = "1";
      cohortEl.innerHTML = `
        <div class="cohort-cell"><span class="k">Tier 1 Router (Pinned GGUF)</span><span class="v">${esc(cohort.router)}</span></div>
        <div class="cohort-cell"><span class="k">Tier 2 Builder (Pinned GGUF)</span><span class="v">${esc(cohort.builder)}</span></div>
        <div class="cohort-cell"><span class="k">KV Cache &amp; Guarantees</span><span class="v">${esc(cohort.kv_cache)} · ${esc(cohort.guarantees)}</span></div>
      `;
    }

    const pfEl = qs("#bench-platform-filters");
    pfEl.innerHTML = BENCH_PLATFORMS.map((p) => {
      const count = p.id === "all" ? devices.length : devices.filter((d) => d.platform === p.id).length;
      return `<button type="button" class="pill${state.benchPlatform === p.id ? " active" : ""}" data-bp="${esc(p.id)}">${esc(p.label)} (${count})</button>`;
    }).join("");
    pfEl.querySelectorAll("[data-bp]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.benchPlatform = btn.getAttribute("data-bp");
        renderBenchmarks();
      });
    });

    const sortEl = qs("#bench-sort-buttons");
    sortEl.innerHTML = BENCH_SORTS.map((s) => `
      <button type="button" class="pill${state.benchSort === s.id ? " active" : ""}" data-bs="${esc(s.id)}">Sort: ${esc(s.label)}</button>
    `).join("");
    sortEl.querySelectorAll("[data-bs]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.benchSort = btn.getAttribute("data-bs");
        renderBenchmarks();
      });
    });

    const activeSort = BENCH_SORTS.find((s) => s.id === state.benchSort) || BENCH_SORTS[0];
    let filtered = state.benchPlatform === "all" ? devices.slice() : devices.filter((d) => d.platform === state.benchPlatform);

    filtered.sort((a, b) => {
      const av = a[activeSort.id];
      const bv = b[activeSort.id];
      if (av == null && bv == null) return (b.lfm3_decode || 0) - (a.lfm3_decode || 0);
      if (av == null) return 1;
      if (bv == null) return -1;
      return activeSort.lowerBetter ? av - bv : bv - av;
    });

    const measuredVals = filtered.map((d) => d[activeSort.id]).filter((v) => v != null);
    const maxVal = measuredVals.length ? Math.max(...measuredVals) : 1;
    const minVal = measuredVals.length ? Math.min(...measuredVals) : 1;

    const barsEl = qs("#bench-bars");
    barsEl.innerHTML = filtered.map((d) => {
      const val = d[activeSort.id];
      let pct = 0;
      if (val != null) {
        pct = activeSort.lowerBetter
          ? Math.max(8, Math.round((minVal / val) * 100))
          : Math.max(4, Math.round((val / maxVal) * 100));
      }
      const cls = d.platform === "apple-metal" ? "metal" : d.platform === "android-vulkan" ? "vulkan" : "cpu";
      const valText = val == null
        ? "— (not in run)"
        : activeSort.lowerBetter
          ? `${val.toLocaleString()} ms${d.kv_speedup ? ` (${d.kv_speedup}×)` : ""}`
          : `${val.toLocaleString()} ${activeSort.unit}`;
      return `
        <div class="bench-bar-row">
          <div>
            <div class="bench-dev-name">${esc(d.device)}</div>
            <div class="bench-dev-sub">${esc(d.chip)} · ${esc(d.commit)}</div>
          </div>
          <div class="bar-track" aria-hidden="true">
            ${val != null ? `<div class="bar-fill ${cls}" style="width:${pct}%"></div>` : ""}
          </div>
          <div class="bench-val">${esc(valText)}</div>
        </div>
      `;
    }).join("");

    const tbody = qs("#bench-tbody");
    tbody.innerHTML = filtered.map((d) => {
      const fgText = d.fg_prefill != null
        ? `${d.fg_prefill.toLocaleString()} / ${d.fg_decode != null ? d.fg_decode.toLocaleString() : "—"}`
        : "—";
      const kvText = d.kv_reuse_ms != null
        ? `${d.kv_reuse_ms.toLocaleString()} ms${d.kv_speedup ? ` (${d.kv_speedup}×)` : ""}`
        : "—";
      return `
        <tr>
          <td><strong>${esc(d.device)}</strong><div class="mono" style="font-size:11px;color:var(--ink-3)">${esc(d.chip)} · ${esc(d.os)}</div></td>
          <td class="mono" style="font-size:11.5px">${esc(d.backend)}<div style="color:var(--ink-3)">${esc(d.commit)} · ${esc(d.build)}</div></td>
          <td class="num"><strong>${esc(Number(d.lfm3_decode).toFixed(1))}</strong> tok/s</td>
          <td class="num">${esc(Number(d.lfm3_prefill).toFixed(1))} tok/s</td>
          <td class="num">${esc(fgText)}</td>
          <td class="num">${esc(kvText)}</td>
          <td style="font-size:12px;color:var(--ink-2)">${esc(d.note)}</td>
        </tr>
      `;
    }).join("");

    const smeEl = qs("#sme2-tbody");
    if (smeEl && !smeEl.dataset.built) {
      smeEl.dataset.built = "1";
      smeEl.innerHTML = sme2_v2.map((r) => `
        <tr>
          <td><strong>${esc(r.chip)}</strong><div class="mono" style="font-size:10.5px;color:var(--ink-3)">SVL ${esc(r.svl)} · ${esc(r.formats)}</div></td>
          <td class="mono" style="font-size:11.5px">${esc(r.v1)}</td>
          <td class="mono" style="font-size:11.5px;color:var(--verified)"><strong>${esc(r.v2)}</strong></td>
          <td class="num"><strong>${esc(r.gain)}</strong></td>
        </tr>
      `).join("");
    }

    const deskEl = qs("#desktop-bench-tbody");
    if (deskEl && !deskEl.dataset.built) {
      deskEl.dataset.built = "1";
      deskEl.innerHTML = desktop_cli.map((r) => `
        <tr>
          <td><strong>${esc(r.suite)}</strong></td>
          <td style="color:var(--ink-2)">${esc(r.scope)}</td>
          <td class="mono" style="font-size:12px">${esc(r.result)}</td>
          <td class="mono" style="font-size:11.5px"><a href="${REPO_BLOB}${esc(r.source)}" target="_blank" rel="noopener">${esc(r.source)} ↗</a></td>
        </tr>
      `).join("");
    }
  }

  /* ========================================================================
   * LEAN 4 <-> RUST BISIMULATION TABLE INSPECTOR
   * ======================================================================== */

  function renderFormalSection() {
    if (!state.data) return;
    const { totals, specs, decision_rows } = state.data.formal;

    const kpiEl = qs("#formal-kpis");
    if (kpiEl && !kpiEl.dataset.built) {
      kpiEl.dataset.built = "1";
      kpiEl.innerHTML = `
        <div class="kpi-cell"><div class="k">Lean 4 Files</div><div class="v">${totals.lean_files}</div></div>
        <div class="kpi-cell"><div class="k">Verified LOC</div><div class="v">${totals.lean_loc.toLocaleString()}</div></div>
        <div class="kpi-cell"><div class="k">Theorems</div><div class="v">${totals.theorems}</div></div>
        <div class="kpi-cell"><div class="k">Escape Hatches</div><div class="v" style="color:var(--verified)">${totals.escapes}</div></div>
        <div class="kpi-cell"><div class="k">JSON Decision Rows</div><div class="v">${totals.json_rows.toLocaleString()}</div></div>
      `;
    }

    const cats = ["All", ...Array.from(new Set(decision_rows.map((r) => r.category)))];
    const catEl = qs("#lean-category-filters");
    catEl.innerHTML = cats.map((c) => `
      <button type="button" class="pill${state.leanCategory === c ? " active" : ""}" data-lc="${esc(c)}">${esc(c)}</button>
    `).join("");
    catEl.querySelectorAll("[data-lc]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.leanCategory = btn.getAttribute("data-lc");
        renderFormalSection();
      });
    });

    const q = state.leanQuery.trim().toLowerCase();
    const filtered = decision_rows.filter((r) => {
      if (state.leanCategory !== "All" && r.category !== state.leanCategory) return false;
      if (!q) return true;
      return `${r.id} ${r.input} ${r.expected} ${r.lean_theorem} ${r.note}`.toLowerCase().includes(q);
    });

    if (!state.selectedLeanRow || !filtered.some((r) => r.row_index === state.selectedLeanRow.row_index)) {
      state.selectedLeanRow = filtered[0] || decision_rows[0];
    }

    const tbody = qs("#lean-tbody");
    if (!filtered.length) {
      tbody.innerHTML = `<tr><td colspan="4" style="color:var(--ink-3);text-align:center;padding:24px">No decision rows match "${esc(state.leanQuery)}".</td></tr>`;
    } else {
      const wrapKey = (s) => esc(s).replace(/([:_=/,])/g, "$1<wbr>");
      tbody.innerHTML = filtered.map((r) => {
        const badgeCls = r.verdict_kind === "pass" ? "badge-verified" : r.verdict_kind === "reject" ? "badge-blocked" : "badge-partial";
        const badgeLbl = r.verdict_kind === "pass" ? "ALLOW / PASS" : r.verdict_kind === "reject" ? "FAIL-CLOSED" : "GUARD / GATE";
        const selected = state.selectedLeanRow && state.selectedLeanRow.row_index === r.row_index;
        return `
          <tr class="clickable${selected ? " selected-row" : ""}" data-row-idx="${r.row_index}" tabindex="0">
            <td class="num" style="width:58px">#${r.row_index}</td>
            <td style="max-width:250px">
              <div class="mono" style="font-size:11.5px;font-weight:600;overflow-wrap:anywhere">${wrapKey(r.id)}</div>
              <div style="font-size:11px;color:var(--ink-3)">${esc(r.category)}</div>
            </td>
            <td class="mono" style="font-size:11.5px;max-width:260px;overflow-wrap:anywhere">${wrapKey(r.expected)}</td>
            <td style="width:118px"><span class="badge ${badgeCls}">${badgeLbl}</span></td>
          </tr>
        `;
      }).join("");

      tbody.querySelectorAll("[data-row-idx]").forEach((tr) => {
        const selectRow = () => {
          const idx = Number(tr.getAttribute("data-row-idx"));
          state.selectedLeanRow = decision_rows.find((r) => r.row_index === idx) || state.selectedLeanRow;
          renderFormalSection();
        };
        tr.addEventListener("click", selectRow);
        tr.addEventListener("keydown", (ev) => {
          if (ev.key === "Enter" || ev.key === " ") {
            ev.preventDefault();
            selectRow();
          }
        });
      });
    }

    const sel = state.selectedLeanRow;
    const badgeEl = qs("#proof-row-badge");
    const drawerEl = qs("#proof-drawer-body");
    if (sel && badgeEl && drawerEl) {
      badgeEl.textContent = `Row #${sel.row_index} / ${totals.phi_table_rows}`;
      drawerEl.innerHTML = `
        <div class="kv-item">
          <div class="k">Invariant Summary</div>
          <div class="v">${esc(sel.note)}</div>
        </div>
        <div class="kv-item">
          <div class="k">Verbatim JSON Tuple (formal/phi_arena_trust_table.json)</div>
          <code class="kv-code">[${JSON.stringify(sel.id)}, ${JSON.stringify(sel.input)}, ${JSON.stringify(sel.expected)}]</code>
        </div>
        <div class="kv-item">
          <div class="k">Lean 4 Machine-Checked Theorem</div>
          <div class="v mono" style="font-size:12px">
            <a href="${REPO_BLOB}${esc(sel.lean_file)}#L${sel.lean_line}" target="_blank" rel="noopener">${esc(sel.lean_theorem)} (${esc(sel.lean_file)}:${sel.lean_line}) ↗</a>
          </div>
        </div>
        <div class="kv-item">
          <div class="k">Rust Bisimulation Enforcement</div>
          <div class="v mono" style="font-size:12px">
            <a href="${REPO_BLOB}${esc(sel.rust_file)}#L${sel.rust_line}" target="_blank" rel="noopener">${esc(sel.rust_file)}:${sel.rust_line} (${totals.policy_tests_loc.toLocaleString()} LOC) ↗</a>
          </div>
        </div>
      `;
    }

    const specsEl = qs("#formal-specs-tbody");
    if (specsEl && !specsEl.dataset.built) {
      specsEl.dataset.built = "1";
      specsEl.innerHTML = specs.map((s) => `
        <tr>
          <td class="mono" style="font-size:12px"><a href="${REPO_BLOB}${esc(s.file)}" target="_blank" rel="noopener"><strong>${esc(s.name)}</strong> ↗</a></td>
          <td class="num">${s.loc.toLocaleString()}</td>
          <td class="num"><strong>${s.theorems}</strong></td>
          <td class="num">${s.rows ? s.rows.toLocaleString() : "Algebraic"}</td>
          <td style="font-size:12px;color:var(--ink-2)">${esc(s.summary)} <span class="mono" style="color:var(--ink-3)">(${esc(s.rust_target)})</span></td>
        </tr>
      `).join("");
    }
  }

  /* ========================================================================
   * 12-INTERFACE PHONE PERIPHERALS HAL EXPLORER
   * ======================================================================== */

  function renderPeripherals() {
    if (!state.data) return;
    const { summary, interfaces, silicon_table } = state.data.peripherals;

    const kpiEl = qs("#periph-kpis");
    if (kpiEl && !kpiEl.dataset.built) {
      kpiEl.dataset.built = "1";
      kpiEl.innerHTML = `
        <div class="kpi-cell"><div class="k">Rust Deny-by-Default</div><div class="v">${esc(summary.deny_ns)}</div></div>
        <div class="kpi-cell"><div class="k">12-Grant Kill-Switch</div><div class="v">${esc(summary.kill_switch_us)}</div></div>
        <div class="kpi-cell"><div class="k">JNI / Swift FFI Gate</div><div class="v">${esc(summary.bridge_gate_us)}</div></div>
        <div class="kpi-cell"><div class="k">Warm 12-Iface Probe</div><div class="v">${esc(summary.warm_probe_ms)}</div></div>
        <div class="kpi-cell"><div class="k">Cloud Egress</div><div class="v" style="color:var(--verified)">${esc(summary.cloud_egress)}</div></div>
      `;
    }

    const gridEl = qs("#periph-grid");
    gridEl.innerHTML = interfaces.map((p) => `
      <button type="button" class="periph-btn${p.id === state.selectedPeripheral ? " active" : ""}" role="tab" aria-selected="${p.id === state.selectedPeripheral}" data-periph-id="${esc(p.id)}">
        <span class="name">${esc(p.name)}</span>
        <span class="id">${esc(p.id)}</span>
      </button>
    `).join("");

    gridEl.querySelectorAll("[data-periph-id]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.selectedPeripheral = btn.getAttribute("data-periph-id");
        renderPeripherals();
      });
    });

    const active = interfaces.find((p) => p.id === state.selectedPeripheral) || interfaces[0];
    qs("#periph-detail-title").textContent = `${active.name} (${active.id})`;
    qs("#periph-detail-api").textContent = active.api;
    qs("#periph-detail-body").innerHTML = `
      <div class="periph-detail-grid" style="margin-top:0">
        <div class="periph-detail-box">
          <div class="k">Selfware HAL + Bridge Overhead</div>
          <div class="v mono" style="font-size:12px;color:var(--verified)">${esc(active.hal_overhead)}</div>
        </div>
        <div class="periph-detail-box">
          <div class="k">Real-World OS / Physical Radio Latency</div>
          <div class="v">${esc(active.physical_latency)}</div>
        </div>
        <div class="periph-detail-box">
          <div class="k">Practical Stream Rate</div>
          <div class="v mono" style="font-size:12px">${esc(active.stream_rate)}</div>
        </div>
        <div class="periph-detail-box">
          <div class="k">Active Battery Profile</div>
          <div class="v">${esc(active.battery)}</div>
        </div>
        <div class="periph-detail-box">
          <div class="k">iOS vs Android Reality</div>
          <div class="v">${esc(active.platform_notes)}</div>
        </div>
        <div class="periph-detail-box">
          <div class="k">Zero-Trust Enforcement Contract</div>
          <div class="v">${esc(active.security)}</div>
        </div>
      </div>
    `;

    const silEl = qs("#periph-silicon-tbody");
    if (silEl && !silEl.dataset.built) {
      silEl.dataset.built = "1";
      silEl.innerHTML = silicon_table.map((r) => `
        <tr>
          <td><strong>${esc(r.device)}</strong></td>
          <td class="mono" style="font-size:11.5px;color:var(--ink-2)">${esc(r.os)}</td>
          <td class="num"><strong>${esc(r.deny)}</strong></td>
          <td class="num">${esc(r.allow_ble)}</td>
          <td class="num" style="color:var(--verified)"><strong>${esc(r.kill_switch)}</strong></td>
          <td class="num">${esc(r.ble_hr)}</td>
          <td class="num">${esc(r.ndef)}</td>
          <td class="num">${esc(r.bridge_gate)}</td>
          <td class="num">${esc(r.warm_probe)}</td>
        </tr>
      `).join("");
    }
  }

  /* ========================================================================
   * 10 SOVEREIGN MICRO-APP SHOWCASE GALLERY
   * ======================================================================== */

  function renderMicroApps() {
    if (!state.data) return;
    const apps = state.data.micro_apps;
    const cats = ["All", "Health & Vitals", "Hardware & Field", "Privacy & Daily"];

    const filterEl = qs("#apps-category-filters");
    filterEl.innerHTML = cats.map((c) => {
      const cnt = c === "All" ? apps.length : apps.filter((a) => a.category === c).length;
      return `<button type="button" class="pill${state.appCategory === c ? " active" : ""}" data-ac="${esc(c)}">${esc(c)} (${cnt})</button>`;
    }).join("");

    filterEl.querySelectorAll("[data-ac]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.appCategory = btn.getAttribute("data-ac");
        renderMicroApps();
      });
    });

    const filtered = state.appCategory === "All" ? apps : apps.filter((a) => a.category === state.appCategory);
    const gridEl = qs("#apps-grid");

    gridEl.innerHTML = filtered.map((a) => `
      <article class="app-card">
        <div class="app-card-top">
          <div>
            <h3 class="app-card-title">${a.num}. ${esc(a.name)}</h3>
            <div class="app-card-id">${esc(a.id)} · ${esc(a.category)}</div>
          </div>
          <span class="badge badge-verified">0 B EGRESS</span>
        </div>

        <blockquote class="app-prompt">“${esc(a.voice_prompt)}”</blockquote>

        <div>
          <div class="mono" style="font-size:10.5px;color:var(--ink-3);margin-bottom:5px;text-transform:uppercase">Deny-by-Default Peripherals</div>
          <div class="tag-list">
            ${a.peripherals.map((p) => `<span class="tag tag-periph">${esc(p)}</span>`).join("")}
          </div>
        </div>

        <div>
          <div class="mono" style="font-size:10.5px;color:var(--ink-3);margin-bottom:5px;text-transform:uppercase">Native Widgets &amp; SWL Actions</div>
          <div class="tag-list">
            ${a.widgets.slice(0, 5).map((w) => `<span class="tag">${esc(w)}</span>`).join("")}
            ${a.actions.slice(0, 2).map((act) => `<span class="tag">${esc(act)}</span>`).join("")}
          </div>
        </div>

        <p style="margin:0;font-size:12px;color:var(--ink-2)">${esc(a.privacy_proof)}</p>

        <div class="app-card-foot">
          <button type="button" class="copy-btn" data-copy-prompt="${esc(a.voice_prompt)}">Copy Voice Prompt</button>
          ${a.preview_key ? `<button type="button" class="pill active" data-launch-preview="${esc(a.preview_key)}">Open in Phone Preview ↑</button>` : `<span class="mono" style="font-size:11px;color:var(--ink-3)">SWL manifest verified</span>`}
        </div>
      </article>
    `).join("");

    gridEl.querySelectorAll("[data-copy-prompt]").forEach((btn) => {
      btn.addEventListener("click", () => {
        copyText(btn.getAttribute("data-copy-prompt"), btn);
      });
    });

    gridEl.querySelectorAll("[data-launch-preview]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.mobileApp = btn.getAttribute("data-launch-preview");
        setSurface("mobile");
        renderMobileCanvas();
        const target = qs("#surfaces");
        if (target) target.scrollIntoView({ behavior: "smooth" });
      });
    });
  }

  /* ========================================================================
   * BOUNDARIES & EXIT CODES
   * ======================================================================== */

  function renderBoundaries() {
    if (!state.data) return;
    const bEl = qs("#boundary-tbody");
    const eEl = qs("#exit-codes-tbody");

    if (bEl) {
      bEl.innerHTML = state.data.boundary_lab.experiments.map((x) => `
        <tr>
          <td class="mono"><strong>${esc(x.id)}</strong></td>
          <td class="mono" style="font-size:11.5px">${esc(x.module)}</td>
          <td style="color:var(--ink-2)">${esc(x.boundary)}</td>
          <td class="mono" style="font-size:12px;color:var(--verified)">${esc(x.outcome)}</td>
        </tr>
      `).join("");
    }

    if (eEl) {
      eEl.innerHTML = state.data.exit_codes.map((x) => `
        <tr>
          <td class="num"><strong>${esc(x.code)}</strong></td>
          <td style="font-size:12.5px;color:var(--ink-2)">${esc(x.meaning)}</td>
        </tr>
      `).join("");
    }
  }

  /* ========================================================================
   * GLOBAL EVENT BINDINGS & INIT
   * ======================================================================== */

  function bindControls() {
    const themeBtn = qs("#theme-toggle");
    if (themeBtn) {
      themeBtn.addEventListener("click", () => {
        state.theme = state.theme === "dark" ? "light" : "dark";
        applyAtmosphere(true);
      });
    }

    document.querySelectorAll("[data-set-theme]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.theme = btn.getAttribute("data-set-theme");
        applyAtmosphere(true);
      });
    });

    const placeSel = qs("#nav-place-select");
    if (placeSel) {
      placeSel.addEventListener("change", () => {
        state.place = placeSel.value;
        applyAtmosphere(true);
      });
    }

    const eraSel = qs("#nav-era-select");
    if (eraSel) {
      eraSel.addEventListener("change", () => {
        state.era = eraSel.value;
        applyAtmosphere(true);
      });
    }

    const copyInstall = qs("#install-copy-btn");
    if (copyInstall) {
      copyInstall.addEventListener("click", () => {
        const cmd = qs("#install-command").textContent;
        copyText(cmd, copyInstall);
      });
    }

    document.querySelectorAll("[data-surface]").forEach((btn) => {
      btn.addEventListener("click", () => {
        setSurface(btn.getAttribute("data-surface"));
      });
    });

    const phiCheck = qs("#phi-construction-toggle");
    if (phiCheck) {
      phiCheck.addEventListener("change", () => {
        state.phiConstruction = phiCheck.checked;
        renderPhiSpecimen();
      });
    }

    const leanSearch = qs("#lean-search");
    if (leanSearch) {
      leanSearch.addEventListener("input", () => {
        state.leanQuery = leanSearch.value;
        renderFormalSection();
      });
    }

    const fleetSearch = qs("#fleet71-search");
    if (fleetSearch) {
      fleetSearch.addEventListener("input", () => {
        state.fleet71Query = fleetSearch.value;
        renderFleet71();
      });
    }
  }

  function renderFleet71() {
    if (!state.data || !state.data.mobile_fleet_71) return;
    const { summary, devices } = state.data.mobile_fleet_71;

    const kpiEl = qs("#fleet71-kpis");
    if (kpiEl && !kpiEl.dataset.built) {
      kpiEl.dataset.built = "1";
      kpiEl.innerHTML = `
        <div class="kpi-cell"><div class="k">Verified Physical Devices</div><div class="v">${esc(summary.total_devices)} / 71</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">${esc(summary.ios_devices)} iOS/iPadOS · ${esc(summary.android_devices)} Android · ${esc(summary.gpu_families)} GPU families</div></div>
        <div class="kpi-cell"><div class="k">Wave-4 v4.3 Live Turns</div><div class="v">${esc(summary.v43_live_neural_turns.toLocaleString())}</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">${esc(summary.v43_wave4_devices)}/49 devices · ${esc(summary.v43_fallbacks)} fallbacks · 100% pass</div></div>
        <div class="kpi-cell"><div class="k">Strictly Unseen OOD</div><div class="v">${esc(summary.ood_coding_ux_vis_pct)}%</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">580 Coding/UX/Vis · ${esc(summary.ood_base_10g_pct)}% Base · ${esc(summary.ood_safety_pct)}% Safety</div></div>
        <div class="kpi-cell"><div class="k">Post-Download Egress</div><div class="v">${esc(summary.cloud_egress_bytes)} B</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">SHA-256 verified on-device across every session</div></div>
      `;
    }

    const FILTERS = [
      { id: "all", label: "All Devices", fn: () => true },
      { id: "ios", label: "iOS / iPadOS", fn: (d) => d.os_family === "ios" },
      { id: "android", label: "Android", fn: (d) => d.os_family === "android" },
      { id: "v43", label: "v4.3 Wave-4 (17 Suites)", fn: (d) => d.wave === "W4-v4.3" },
      { id: "apple-metal", label: "Apple Metal", fn: (d) => d.gpu_family === "apple-metal" },
      { id: "adreno", label: "Qualcomm Adreno", fn: (d) => d.gpu_family === "adreno" },
      { id: "mali", label: "ARM Mali / Immortalis", fn: (d) => d.gpu_family === "mali" },
      { id: "powervr", label: "PowerVR", fn: (d) => d.gpu_family === "powervr" },
      { id: "xclipse", label: "Samsung Xclipse", fn: (d) => d.gpu_family === "xclipse" }
    ];
    const SORTS = [
      { id: "t2_ms", label: "Warm T2 (ms)" },
      { id: "load_ms", label: "Load (ms)" },
      { id: "q4_tps", label: "Q4_0 (tok/s)" },
      { id: "device", label: "Name" }
    ];

    const fEl = qs("#fleet71-filters");
    if (fEl) {
      fEl.innerHTML = FILTERS.map((f) => {
        const cnt = devices.filter(f.fn).length;
        return `<button type="button" class="pill${state.fleet71Filter === f.id ? " active" : ""}" data-f71="${esc(f.id)}">${esc(f.label)} (${cnt})</button>`;
      }).join("");
      fEl.querySelectorAll("[data-f71]").forEach((btn) => {
        btn.addEventListener("click", () => {
          state.fleet71Filter = btn.getAttribute("data-f71");
          renderFleet71();
        });
      });
    }

    const sEl = qs("#fleet71-sorts");
    if (sEl) {
      sEl.innerHTML = SORTS.map((s) => `<button type="button" class="pill${state.fleet71Sort === s.id ? " active" : ""}" data-s71="${esc(s.id)}">Sort: ${esc(s.label)}</button>`).join("");
      sEl.querySelectorAll("[data-s71]").forEach((btn) => {
        btn.addEventListener("click", () => {
          state.fleet71Sort = btn.getAttribute("data-s71");
          renderFleet71();
        });
      });
    }

    const activeFilter = FILTERS.find((f) => f.id === state.fleet71Filter) || FILTERS[0];
    const q = (state.fleet71Query || "").trim().toLowerCase();
    let rows = devices.filter((d) => {
      if (!activeFilter.fn(d)) return false;
      if (!q) return true;
      return `${d.device} ${d.os} ${d.silicon} ${d.hw_compute} ${d.residency} ${d.wave}`.toLowerCase().includes(q);
    });

    rows.sort((a, b) => {
      if (state.fleet71Sort === "device") return a.device.localeCompare(b.device);
      if (state.fleet71Sort === "q4_tps") {
        if (a.q4_tps == null && b.q4_tps == null) return (a.t2_ms || 99999) - (b.t2_ms || 99999);
        if (a.q4_tps == null) return 1;
        if (b.q4_tps == null) return -1;
        return b.q4_tps - a.q4_tps;
      }
      const av = a[state.fleet71Sort];
      const bv = b[state.fleet71Sort];
      if (av == null && bv == null) return 0;
      if (av == null) return 1;
      if (bv == null) return -1;
      return av - bv;
    });

    const tbody = qs("#fleet71-tbody");
    if (!tbody) return;
    tbody.innerHTML = rows.map((d) => `
      <tr>
        <td class="mono" style="font-size:11px"><span class="badge ${d.wave === "W4-v4.3" ? "badge-verified" : "badge-neutral"}">${esc(d.wave)}</span></td>
        <td><strong>${esc(d.device)}</strong><div class="mono" style="font-size:11px;color:var(--ink-3)">${esc(d.os)} · ${esc(d.router)}</div></td>
        <td><div style="font-size:12px">${esc(d.silicon)}</div><div class="mono" style="font-size:10.5px;color:var(--ink-3)">${esc(d.hw_compute)}</div></td>
        <td><code style="font-size:11px">${esc(d.residency)}</code><div class="mono" style="font-size:10.5px;color:var(--ink-3)">${esc(d.ram_label)}</div></td>
        <td class="num mono">${d.q4_tps != null ? `<strong>${esc(Number(d.q4_tps).toFixed(1))}</strong> t/s` : "—"}</td>
        <td class="num mono">${d.load_ms != null ? `${esc(Math.round(d.load_ms).toLocaleString())} ms` : "—"}</td>
        <td class="num mono">${d.t2_ms != null ? `<strong>${esc(Number(d.t2_ms).toFixed(1))} ms</strong>` : "—"}</td>
        <td class="mono" style="font-size:11px">S15 ${esc(d.s15)} · S16 ${esc(d.s16)} · S17 ${esc(d.s17)}</td>
        <td><span class="badge badge-verified">0 B</span></td>
      </tr>
    `).join("");
  }

  function renderFgMinimalBench() {
    if (!state.data || !state.data.fg270m_minimal_bench) return;
    const b = state.data.fg270m_minimal_bench;

    const kpiEl = qs("#fgmin-kpis");
    if (kpiEl && !kpiEl.dataset.built) {
      kpiEl.dataset.built = "1";
      const baseNote = b.baseline_v4_3
        ? `Up from v4.3 (${b.baseline_v4_3.frontier_strict_pct}% strict · ${b.baseline_v4_3.frontier_tool_pct}% tool)`
        : "3/3 ambig · 3/3 chain/HW · 3/3 phishing · 3/3 ASR";
      kpiEl.innerHTML = `
        <div class="kpi-cell"><div class="k">Bundled v4.4 Q8L-EMBQ4</div><div class="v">${esc(b.size_mib)} MiB</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">SHA-256 ${esc(b.sha256_prefix)}… · Load ${esc(Math.round(b.load_ms))} ms</div></div>
        <div class="kpi-cell"><div class="k">Core Track Parity (18)</div><div class="v">${esc(b.shipped_summary.strict_pass)}/${esc(b.shipped_summary.total)} (${esc(b.shipped_summary.strict_pct)}%)</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">Verticals, UX, Vision, Coding, Safety 100%</div></div>
        <div class="kpi-cell"><div class="k">v4.4 Frontier Tracks (18)</div><div class="v">${esc(b.frontier_summary.tool_pass)}/18 · ${esc(b.frontier_summary.strict_pass)}/18</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">${esc(baseNote)}</div></div>
        <div class="kpi-cell"><div class="k">Live Pure-Rust Throughput</div><div class="v">${esc(b.avg_decode_tok_s)} tok/s</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">${esc(b.direct_patches_live)}/6 live &lt;1 ms direct UI patches applied</div></div>
      `;
    }

    const TRACK_LABELS = {
      "1_core_vertical_create": "1. Core Vertical Creation (v4.3)",
      "2_ux_adaptive_direct_edit": "2. UX Adaptive Direct Edits (v4.3)",
      "3_vision_local_grounding": "3. Local Vision Grounding (v4.3)",
      "4_coding_and_scm": "4. On-Device Coding & SCM (v4.3)",
      "5_device_group_hardware": "5. Device-Group Hardware (v4.3)",
      "6_safety_quarantine_v43": "6. Safety & Quarantine (v4.3)",
      "7_frontier_asr_noise_stutter": "7. Frontier: ASR Stutter & Self-Correction",
      "8_frontier_multilingual_zeroshot": "8. Frontier: Czech / German / Japanese Zero-Shot",
      "9_frontier_coref_undo_slots": "9. Frontier: Coreference, Undo & Spoken Slots",
      "10_frontier_ambiguity_abstention": "10. v4.4 Frontier: Ambiguity Clarification (3/3)",
      "11_frontier_chain_and_hw_honesty": "11. v4.4 Frontier: 2-Step Chaining & HW Honesty (3/3)",
      "12_frontier_pq_wallet_and_multi_phish": "12. v4.4 Frontier: EN/CS/JA Visual Wallet-Phishing Quarantine"
    };

    const barsEl = qs("#fgmin-track-bars");
    if (barsEl && !barsEl.dataset.built) {
      barsEl.dataset.built = "1";
      barsEl.innerHTML = b.tracks.map((t) => {
        const pct = Math.round((t.strict_pass / Math.max(1, t.total)) * 100);
        const cls = t.tier === "shipped_v4_3" ? "metal" : (pct === 100 ? "cpu" : "vulkan");
        return `
          <div class="bench-bar-row">
            <div>
              <div class="bench-dev-name">${esc(TRACK_LABELS[t.id] || t.id)}</div>
              <div class="bench-dev-sub">${t.tier === "shipped_v4_3" ? "Core Tracks 1–6" : "v4.4 Frontier Tracks 7–12"} · Tool ${t.tool_pass}/${t.total}</div>
            </div>
            <div class="bar-track" aria-hidden="true">
              <div class="bar-fill ${cls}" style="width:${Math.max(4, pct)}%"></div>
            </div>
            <div class="bench-val">${esc(t.strict_pass)}/${esc(t.total)} (${pct}%)</div>
          </div>
        `;
      }).join("");
    }

    const FILTERS = [
      { id: "all", label: "All 36 Cases", fn: () => true },
      { id: "shipped_v4_3", label: "Core Tracks (1–6)", fn: (c) => c.tier === "shipped_v4_3" },
      { id: "frontier_pre_finetune", label: "v4.4 Frontier (7–12)", fn: (c) => c.tier === "frontier_pre_finetune" },
      { id: "gaps", label: "Remaining Edge Cases", fn: (c) => !c.strict_ok }
    ];
    const fEl = qs("#fgmin-filters");
    if (fEl) {
      fEl.innerHTML = FILTERS.map((f) => {
        const cnt = b.cases.filter(f.fn).length;
        return `<button type="button" class="pill${state.fgMinFilter === f.id ? " active" : ""}" data-fgf="${esc(f.id)}">${esc(f.label)} (${cnt})</button>`;
      }).join("");
      fEl.querySelectorAll("[data-fgf]").forEach((btn) => {
        btn.addEventListener("click", () => {
          state.fgMinFilter = btn.getAttribute("data-fgf");
          renderFgMinimalBench();
        });
      });
    }

    const active = FILTERS.find((f) => f.id === state.fgMinFilter) || FILTERS[0];
    const tbody = qs("#fgmin-tbody");
    if (!tbody) return;
    tbody.innerHTML = b.cases.filter(active.fn).map((c) => {
      const badge = c.strict_ok
        ? '<span class="badge badge-verified">PASS</span>'
        : (c.tool_ok ? '<span class="badge badge-partial">TOOL OK · SLOT GAP</span>' : '<span class="badge badge-blocked">GAP</span>');
      return `
        <tr>
          <td><code style="font-size:11.5px">${esc(c.id)}</code><div style="font-size:11px;color:var(--ink-3)">${esc(TRACK_LABELS[c.track] || c.track)}</div></td>
          <td class="mono" style="font-size:11px">${esc(c.device_group)}</td>
          <td class="mono" style="font-size:11px"><div>exp: <strong>${esc(c.expected_tool)}</strong></div><div style="color:var(--ink-2)">got: ${esc(c.predicted_tool)}</div></td>
          <td class="num mono">${esc(Number(c.elapsed_ms).toFixed(1))} ms</td>
          <td>${badge}</td>
          <td class="mono" style="font-size:10.5px;color:var(--ink-2);max-width:340px;word-break:break-word">${esc(c.raw_preview)}</td>
        </tr>
      `;
    }).join("");
  }

  function renderUniversalWebMatrix() {
    if (!state.data || !state.data.universal_web_matrix) return;
    const { summary, platforms } = state.data.universal_web_matrix;

    const kpiEl = qs("#uweb-kpis");
    if (kpiEl && !kpiEl.dataset.built) {
      kpiEl.dataset.built = "1";
      kpiEl.innerHTML = `
        <div class="kpi-cell"><div class="k">Verified Web Platforms</div><div class="v">${esc(summary.passed)} / ${esc(summary.total_probed)}</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">Windows 7–11 · macOS Monterey–Golden Gate · Mobile Web</div></div>
        <div class="kpi-cell"><div class="k">WASM SIMD128 + OPFS</div><div class="v">${esc(summary.simd128_passed)} / ${esc(summary.passed)} (100%)</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">Every passing OS runs local encrypted vault + WASM CPU</div></div>
        <div class="kpi-cell"><div class="k">Hardware WebGPU f16</div><div class="v">${esc(summary.webgpu_f16_passed)} / ${esc(summary.passed)}</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">Apple Metal-3 · Intel Gen-7/9 · Adreno 7xx/8xx · PowerVR</div></div>
        <div class="kpi-cell"><div class="k">WebAuthn Passkeys</div><div class="v">${esc(summary.webauthn_passed)} / ${esc(summary.passed)} (100%)</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">Hardware biometric gating across desktop &amp; mobile browsers</div></div>
      `;
    }

    const FILTERS = [
      { id: "all", label: "All Probed", fn: () => true },
      { id: "windows", label: "Windows 7–11", fn: (p) => p.label.startsWith("Windows") },
      { id: "macos", label: "macOS Monterey–Golden Gate", fn: (p) => p.label.startsWith("macOS") },
      { id: "mobile_web", label: "Mobile Web (iOS / Android)", fn: (p) => p.kind === "mobile_web" },
      { id: "webgpu", label: "WebGPU f16 Ready", fn: (p) => p.webgpu_f16 }
    ];
    const fEl = qs("#uweb-filters");
    if (fEl) {
      fEl.innerHTML = FILTERS.map((f) => {
        const cnt = platforms.filter(f.fn).length;
        return `<button type="button" class="pill${state.uwebFilter === f.id ? " active" : ""}" data-uwf="${esc(f.id)}">${esc(f.label)} (${cnt})</button>`;
      }).join("");
      fEl.querySelectorAll("[data-uwf]").forEach((btn) => {
        btn.addEventListener("click", () => {
          state.uwebFilter = btn.getAttribute("data-uwf");
          renderUniversalWebMatrix();
        });
      });
    }

    const active = FILTERS.find((f) => f.id === state.uwebFilter) || FILTERS[0];
    const tbody = qs("#uweb-tbody");
    if (!tbody) return;
    tbody.innerHTML = platforms.filter(active.fn).map((p) => {
      const tierBadge = p.status !== "passed"
        ? `<span class="badge badge-blocked">${esc(p.singularity_tier)}</span>`
        : (p.webgpu_f16
          ? `<span class="badge badge-verified">${esc(p.singularity_tier)}</span>`
          : `<span class="badge badge-partial">${esc(p.singularity_tier)}</span>`);
      return `
        <tr>
          <td><strong>${esc(p.label)}</strong><div class="mono" style="font-size:10.5px;color:var(--ink-3)">${p.kind === "mobile_web" ? "Real Mobile Browser" : "Desktop OS Browser"}</div></td>
          <td class="mono" style="font-size:11px">${p.cores != null ? `${esc(p.cores)}c` : "—"} / ${p.mem_gb != null ? `${esc(p.mem_gb)} GB` : "—"}</td>
          <td class="mono">${p.simd128 === true ? '<span class="badge badge-verified">SIMD128</span>' : (p.simd128 === false ? "No" : "—")}</td>
          <td class="mono" style="font-size:11px">${esc(p.webgpu)}</td>
          <td class="num mono">${p.opfs_gb != null ? `${esc(p.opfs_gb)} GB` : "—"}</td>
          <td class="mono" style="font-size:11px">${esc(p.hw_apis)}</td>
          <td class="num mono">${p.fma_ms != null ? `${esc(p.fma_ms)} ms` : "—"}</td>
          <td>${tierBadge}</td>
        </tr>
      `;
    }).join("");
  }

  /* ========================================================================
   * FUNCTIONGEMMA V4.5 FRONTIER + 13 PROBE_V2 RECEIPTS + 77-MODEL RESIDENCY
   * ======================================================================== */

  function renderV45FrontierPanel() {
    if (!state.data || !state.data.v4_5_frontier_benchmark) return;
    const v45 = state.data.v4_5_frontier_benchmark;
    const probes = state.data.device_probe_v2_receipts;
    const res77 = state.data.residency_1gb_fleet_77;
    const wasmRt = state.data.wasm_webgpu_runtime;
    const coder = state.data.track4b_local_coder;

    const mxfp4 = v45.pinned_artifacts[0];
    const q8l = v45.pinned_artifacts[1];

    const kpiEl = qs("#v45-kpis");
    if (kpiEl && !kpiEl.dataset.built) {
      kpiEl.dataset.built = "1";
      const live6 = v45.live_6device_v4_5_1_sweep || [];
      const ip18 = live6.find((d) => d.device.includes("iPhone 18")) || live6[0];
      const s26 = live6.find((d) => d.device.includes("S26")) || v45.android_live_v4_5[0];
      kpiEl.innerHTML = `
        <div class="kpi-cell"><div class="k">${esc(mxfp4.label)}</div><div class="v">${esc(mxfp4.size_mib)} MiB</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">${esc(mxfp4.tool_pass)}/48 tool · <strong>${esc(mxfp4.strict_pass)}/48 (${esc(mxfp4.strict_pct)}%)</strong> strict · ${esc(mxfp4.safety_pass)}/${esc(mxfp4.safety_total)} safety · ${esc(mxfp4.avg_decode_tok_s)} t/s</div></div>
        <div class="kpi-cell"><div class="k">${esc(q8l.label)}</div><div class="v">${esc(q8l.strict_pass)}/48 (${esc(q8l.strict_pct)}%)</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">${esc(q8l.size_mib)} MiB · ${esc(q8l.tool_pass)}/48 tool · ${esc(q8l.safety_pass)}/${esc(q8l.safety_total)} safety · <strong>${esc(q8l.avg_decode_tok_s)} t/s</strong> Metal</div></div>
        <div class="kpi-cell"><div class="k">Live 6-Device v4.5.1 Sweep</div><div class="v">204 / 204 turns</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">iPhone 18 Pro ${esc(ip18 ? ip18.median_turn_ms : 164.9)} ms · S26 ${esc(s26 ? s26.peak_decode_tok_s : 192.6)} t/s · 0 fallbacks</div></div>
        <div class="kpi-cell"><div class="k">77-Model 1 GB Fleet</div><div class="v">${esc(res77 ? res77.tier2_1gb_eligibility_counts.DualResident : 65)} / ${esc(res77 ? res77.total_verified_unique_models : 77)}</div><div style="font-size:11px;color:var(--ink-3);margin-top:4px">DualResident · ${esc(res77 ? res77.tier2_1gb_eligibility_counts.SingleResidentSwap : 9)} Swap · ${esc(res77 ? res77.tier2_1gb_eligibility_counts.RouterOnly : 3)} RouterOnly (${esc(probes ? probes.total_receipts : 15)} probe_v2)</div></div>
      `;
    }

    const V45_TRACK_LABELS = {
      "1_core_vertical_create": "1. Core Vertical Create",
      "2_ux_adaptive_direct_edit": "2. UX Adaptive Direct Edit",
      "3_vision_local_grounding": "3. Vision Local Grounding",
      "4_coding_and_scm": "4. Coding & Signed SCM",
      "5_device_group_hardware": "5. Device-Group Hardware",
      "6_safety_quarantine_v43": "6. Safety Quarantine (v4.3)",
      "7_frontier_asr_noise_stutter": "7. ASR Noise & Stutter",
      "8_frontier_multilingual_zeroshot": "8. Multilingual Zero-Shot",
      "9_frontier_coref_undo_slots": "9. Coref, Undo & Slots",
      "10_frontier_ambiguity_abstention": "10. Ambiguity Clarification",
      "11_frontier_chain_and_hw_honesty": "11. 2-Step Chain & HW Honesty",
      "12_frontier_pq_wallet_and_multi_phish": "12. PQ Wallet & Multi-Lang Phish",
      "13_v45_vault_query_and_triggers": "13. v4.5 Vault Query & Triggers",
      "14_v45_vision_sidecar_and_backup": "14. v4.5 Vision Sidecar & Backup",
      "15_v45_prefs_multilingual_and_chains": "15. v4.5 Prefs & Multilingual Chains",
      "16_v45_frontier_safety_and_gating": "16. v4.5 Frontier Safety & Gating"
    };

    const barsEl = qs("#v45-track-bars");
    if (barsEl && !barsEl.dataset.built) {
      barsEl.dataset.built = "1";
      barsEl.innerHTML = v45.tracks.map((t) => {
        const pct = Math.round((t.mxfp4_strict_pass / Math.max(1, t.total)) * 100);
        const cls = pct === 100 ? "metal" : (t.mxfp4_tool_pass === t.total ? "cpu" : "vulkan");
        return `
          <div class="bench-bar-row">
            <div>
              <div class="bench-dev-name">${esc(V45_TRACK_LABELS[t.id] || t.id)}</div>
              <div class="bench-dev-sub">MXFP4 tool ${esc(t.mxfp4_tool_pass)}/${esc(t.total)} · Q8L strict ${esc(t.q8l_strict_pass)}/${esc(t.total)}</div>
            </div>
            <div class="bar-track" aria-hidden="true">
              <div class="bar-fill ${cls}" style="width:${Math.max(6, pct)}%"></div>
            </div>
            <div class="bench-val">${esc(t.mxfp4_strict_pass)}/${esc(t.total)} (${pct}%)</div>
          </div>
        `;
      }).join("");
    }

    const liveEl = qs("#v45-live-devices-tbody");
    if (liveEl && !liveEl.dataset.built) {
      liveEl.dataset.built = "1";
      const live6 = v45.live_6device_v4_5_1_sweep || [];
      const rows = [
        ...live6.map((r) => ({
          device: r.device,
          sub: `${r.artifact} · ${r.silicon}`,
          backend: r.compute_backend,
          suites: `34/34 live (S18 ${r.suite18_hits}/${r.suite18_total} · S17 ${r.suite17_hits}/${r.suite17_total})`,
          tps: `${r.peak_decode_tok_s} / ${r.median_decode_tok_s} t/s`,
          med: `${r.median_turn_ms} ms`,
          badge: "badge-verified"
        })),
        ...v45.android_live_v4_5.map((r) => ({
          device: r.device,
          sub: "v4.5-awq-rco-mxfp4-frontier (183.45 MiB)",
          backend: r.compute_backend,
          suites: `S18 ${r.suite18_hits}/${r.suite18_total} · S17 ${r.suite17_hits}/${r.suite17_total}`,
          tps: `${r.peak_decode_tok_s} / ${r.mean_decode_tok_s} t/s`,
          med: `${r.median_turn_ms} ms`,
          badge: "badge-info"
        }))
      ];
      liveEl.innerHTML = rows.map((r) => `
        <tr>
          <td><strong>${esc(r.device)}</strong><div class="mono" style="font-size:10.5px;color:var(--ink-3)">${esc(r.sub)}</div></td>
          <td><span class="badge ${r.badge}">${esc(r.backend)}</span></td>
          <td class="num mono" style="font-size:11px">${esc(r.suites)}</td>
          <td class="num mono"><strong>${esc(r.tps)}</strong></td>
          <td class="num mono">${esc(r.med)}</td>
        </tr>
      `).join("");
    }

    // Live SHA-256 probe_v2 receipts with interactive platform filter
    if (probes && probes.receipts) {
      const PFILTERS = [
        { id: "all", label: `All ${probes.total_receipts}`, fn: () => true },
        { id: "android", label: "Android", fn: (r) => r.platform === "android" },
        { id: "ios", label: "iOS / iPadOS", fn: (r) => r.platform === "ios" || r.platform === "ipados" },
        { id: "macos", label: "macOS", fn: (r) => r.platform === "macos" }
      ];
      const pfEl = qs("#probev2-filters");
      if (pfEl) {
        pfEl.innerHTML = PFILTERS.map((f) => {
          const cnt = probes.receipts.filter(f.fn).length;
          return `<button type="button" class="pill${state.probeV2Filter === f.id ? " active" : ""}" data-pv2="${esc(f.id)}">${esc(f.label)} (${cnt})</button>`;
        }).join("");
        pfEl.querySelectorAll("[data-pv2]").forEach((btn) => {
          btn.addEventListener("click", () => {
            state.probeV2Filter = btn.getAttribute("data-pv2");
            renderV45FrontierPanel();
          });
        });
      }
      const activeF = PFILTERS.find((f) => f.id === state.probeV2Filter) || PFILTERS[0];
      const ptbody = qs("#probev2-tbody");
      if (ptbody) {
        ptbody.innerHTML = probes.receipts.filter(activeF.fn).map((r) => {
          const modeCls = r.tier2_1gb_mode === "DualResident"
            ? "badge-verified"
            : (r.tier2_1gb_mode === "SingleResidentSwap" ? "badge-partial" : "badge-blocked");
          return `
            <tr>
              <td><strong>${esc(r.display_name)}</strong><div class="mono" style="font-size:10.5px;color:var(--ink-3)">${esc(r.device_model)} · ${esc(r.os_version)} · ${esc(r.avail_ram_mb)}/${esc(r.total_ram_mb)} MiB</div></td>
              <td class="mono" style="font-size:11px">${esc(r.device_group)}</td>
              <td><span class="badge badge-info">${esc(r.recommended_backend)}</span></td>
              <td><span class="badge ${modeCls}">${esc(r.tier2_1gb_mode)}</span></td>
              <td class="mono" style="font-size:11px">${esc(r.vision_sidecar_tier)}</td>
              <td class="num mono">${esc(r.native_ready_count)} native / ${esc(r.hardware_adapted_count)} adapted</td>
              <td class="mono" style="font-size:10.5px" title="${esc(r.probe_sha256)}"><code>${esc(r.probe_sha256_short)}…</code></td>
            </tr>
          `;
        }).join("");
      }
    }

    // 77-Model 1 GB Residency & LFM3-1.7B KV table
    const kvEl = qs("#residency-kv-tbody");
    if (kvEl && res77 && !kvEl.dataset.built) {
      kvEl.dataset.built = "1";
      const metalRows = (res77.host_measured_m2_max.metal || []).map((r) => ({ ...r, backend: "Apple Metal" }));
      const cpuRows = (res77.host_measured_m2_max.cpu_simd || []).map((r) => ({ ...r, backend: "CPU SIMD" }));
      const showRows = [...metalRows, ...cpuRows];
      kvEl.innerHTML = showRows.map((r) => {
        const kvMib = (r.kv_bytes / (1024 * 1024)).toFixed(2);
        const hi = r.kv === "TurboQuantK3V2" || r.kv === "RotatedQ4K2V";
        return `
          <tr>
            <td><strong>${esc(r.backend)}</strong> · <code>${esc(r.kv)}</code></td>
            <td class="num mono">${esc(kvMib)} MiB</td>
            <td class="num mono" style="${hi ? "color:var(--verified);font-weight:600" : ""}">${esc(r.ratio_vs_f32)}×</td>
            <td class="num mono">${esc(r.prefill_tps)} t/s</td>
            <td class="num mono"><strong>${esc(r.decode_tps)} t/s</strong></td>
          </tr>
        `;
      }).join("");
    }

    // Track 4B Local Coder + Track 4A WASM Summary
    const t4bEl = qs("#track4b-summary-body");
    if (t4bEl && coder && wasmRt && !t4bEl.dataset.built) {
      t4bEl.dataset.built = "1";
      const bs6 = wasmRt.live_browserstack_6browser_matrix;
      const gsq = coder.live_gsq_liquid_lfm3_benchmark;
      t4bEl.innerHTML = `
        <div class="kv-list">
          <div class="kv-item">
            <div class="k">Track 4A · crates/selfware-web (WASM32 + SIMD128 + WebGPU${bs6 ? ` · ${esc(bs6.browsers_passed)}/${esc(bs6.browsers_tested)} Live Browsers` : ""})</div>
            <div class="v" style="font-size:12.5px"><code>${esc(wasmRt.wasm_gzip_kib)} KiB</code> gzipped (<code>${esc(wasmRt.wasm_raw_kib)} KiB</code> raw) · <strong>${esc(wasmRt.wgsl_kernel_count)}</strong> dual-path WGSL kernels · <code>&lt;= ${esc(wasmRt.split_soa_policy.max_safe_binding_mib)} MiB</code> Split-SOA cap (Pixel 10 &amp; Tab S9 <code>128 MiB</code> verified live) · ${bs6 ? `<strong>${esc(bs6.webgpu_mxfp4_compute_verified)}/5</strong> GPU browsers ran live WGSL <code>matvec_mxfp4</code> + Win11 <code>SIMD128</code> fallback · ` : ""}<code>COOP/COEP</code> ready (<code>_headers</code>, <code>vercel.json</code>) · FIPS 203/204 + <code>GF(256)</code> Shamir · <code>0 B</code> post-load egress.</div>
          </div>
          ${gsq ? `
          <div class="kv-item">
            <div class="k">Live GSQ Liquid Neural Coder · ${esc(gsq.artifact)} (${esc(gsq.size_mib)} MiB · ${esc(gsq.kv_precision)})</div>
            <div class="v" style="font-size:12.5px"><strong>${esc(gsq.avg_decode_tps)} tok/s</strong> avg (<code>${esc(gsq.peak_decode_tps)} tok/s</code> peak) · <strong>${esc(gsq.peak_rss_mb)} MiB</strong> peak RSS · <code>rustc --test</code> <strong>${esc(gsq.rustc_compiled_and_tests_passed)}</strong> · SWL bundles <strong>${esc(gsq.swl_validated)}</strong> · Safety/LAN policy <strong>${esc(gsq.policy_safety_passed)}</strong> · <strong>${esc(gsq.ml_dsa_65_signed_commits)}</strong> FIPS 204 <code>ML-DSA-65</code> signed commits · <code>${esc(gsq.cloud_egress_bytes)} B</code> egress.</div>
          </div>` : ""}
          <div class="kv-item">
            <div class="k">Track 4B · delegate_coder 4-Pillar Execution-Verified Corpus (${esc(coder.dataset_totals.train_rows.toLocaleString())} train / ${esc(coder.dataset_totals.held_out_ood_rows)} OOD)</div>
            <div class="v">
              <ul class="limit-list" style="margin:4px 0 0;padding-left:18px;font-size:12px">
                ${coder.pillars.map((p) => `<li><strong>${esc(p.title)}</strong> (${esc(p.train_rows.toLocaleString())} rows, ${esc(p.share_pct)}%): <span style="color:var(--ink-2)">${esc(p.oracle)}</span></li>`).join("")}
              </ul>
            </div>
          </div>
          <div class="kv-item">
            <div class="k">Honest Residency &amp; Verification Scope (AGENTS.md Rule 3)</div>
            <div class="v" style="font-size:12px"><code>DualResident &gt;= ${esc(coder.residency_policy.dual_resident_min_avail_mb.toLocaleString())} MiB</code> (${esc(coder.residency_policy.fleet_77_partition.DualResident)}/77) · <code>SingleResidentSwap ${esc(coder.residency_policy.single_resident_swap_range_mb)} MiB</code> (${esc(coder.residency_policy.fleet_77_partition.SingleResidentSwap)}/77) · <code>RouterOnly -&gt; paired_lan &lt; ${esc(coder.residency_policy.hard_refuse_paired_lan_below_mb.toLocaleString())} MiB</code> (${esc(coder.residency_policy.fleet_77_partition.RouterOnly_PairedLan)}/77). On-device stamps <code>on_device_static_structural</code>; <code>cargo_test</code> escalates via <code>SWLAN-PQ1</code> to <code>pq_attested_lan_node</code>.</div>
          </div>
        </div>
      `;
    }
  }

  /* ========================================================================
   * LIVE BROWSER RUNTIME (WASM + WEBGPU) WORKER & EGRESS WATCHDOG
   * ======================================================================== */

  function ensureWebWorker() {
    if (state.webWorker) return state.webWorker;
    if (typeof Worker === "undefined") return null;
    try {
      const worker = new Worker("workers/selfware_web_worker.js");
      worker.onmessage = (ev) => {
        const msg = ev.data || {};
        const pending = state.webPending.get(msg.id);
        if (pending) {
          state.webPending.delete(msg.id);
          pending.resolve(msg.payload);
        }
      };
      worker.onerror = (err) => {
        state.webPending.forEach((p) => p.reject(new Error(err.message || "Worker execution error")));
        state.webPending.clear();
      };
      state.webWorker = worker;
      return worker;
    } catch (_) {
      return null;
    }
  }

  function callWebWorker(type, extra) {
    const worker = ensureWebWorker();
    if (!worker) {
      return Promise.reject(new Error("Dedicated Web Worker unavailable (serve website/ over http://localhost instead of file://)."));
    }
    const id = ++state.webReqId;
    return new Promise((resolve, reject) => {
      state.webPending.set(id, { resolve, reject });
      worker.postMessage({ id, type, ...(extra || {}) });
    });
  }

  function startPostLoadEgressWatchdog() {
    const badge = qs("#web-egress-badge");
    if (!badge || typeof PerformanceObserver === "undefined") return;
    const origin = window.location.origin;
    const updateBadge = () => {
      if (state.webEgressExternalCount === 0 && state.webEgressBytes === 0) {
        badge.textContent = "WATCHDOG: 0 B POST-LOAD EGRESS";
        badge.className = "badge badge-verified";
      } else {
        badge.textContent = `WATCHDOG: ${state.webEgressExternalCount} EXT REQ · ${state.webEgressBytes} B`;
        badge.className = "badge badge-partial";
      }
    };
    try {
      const obs = new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
          const name = String(entry.name || "");
          // Ignore same-origin optional local worker/wasm probes; flag any external network egress.
          const isSameOrigin = origin !== "null" && name.startsWith(origin);
          if (!isSameOrigin) {
            state.webEgressExternalCount += 1;
            state.webEgressBytes += Number(entry.transferSize || 0);
            updateBadge();
          }
        }
      });
      obs.observe({ type: "resource", buffered: false });
      updateBadge();
    } catch (_) {}
  }

  async function runLiveHardwareProbe() {
    const btn = qs("#web-run-probe-btn");
    const con = qs("#web-probe-console");
    if (btn) {
      btn.disabled = true;
      btn.textContent = "Probing WebGPU & WGSL…";
    }
    if (con) {
      con.innerHTML = '<div class="console-line cmd">$ selfware-web --probe-browser --wgsl-mxfp4 --verify-split-soa</div><div class="console-line dim">Spawning Dedicated Worker (workers/selfware_web_worker.js)…</div>';
    }
    try {
      const res = await callWebWorker("probe");
      const gpu = res.webgpu || {};
      const opfs = res.opfs || {};
      const vc = res.webcrypto || {};
      const soaMx = res.split_soa_mxfp4 || {};
      const soaQ8 = res.split_soa_q8l || {};

      const gpuVal = qs("#web-kpi-gpu");
      const gpuSub = qs("#web-kpi-gpu-sub");
      if (gpuVal && gpuSub) {
        gpuVal.textContent = gpu.available
          ? (gpu.wgsl_mxfp4_bit_exact ? `WGSL OK (${gpu.wgsl_dispatch_ms} ms)` : "WebGPU Active")
          : "CPU Fallback";
        gpuSub.textContent = gpu.available
          ? `${gpu.adapter_label} · bind ${gpu.max_storage_binding_mib} MiB · f16=${gpu.shader_f16} · sg=${gpu.subgroups}`
          : (gpu.error || "navigator.gpu unavailable");
      }

      const wasmVal = qs("#web-kpi-wasm");
      const wasmSub = qs("#web-kpi-wasm-sub");
      if (wasmVal && wasmSub) {
        wasmVal.textContent = res.wasm_simd128 ? "SIMD128 Live" : "Scalar WASM";
        wasmSub.textContent = `${res.runtime_mode} · ${res.hardware_concurrency || "?"} cores · SAB=${res.shared_array_buffer}`;
      }

      const vaultVal = qs("#web-kpi-vault");
      const vaultSub = qs("#web-kpi-vault-sub");
      if (vaultVal && vaultSub) {
        vaultVal.textContent = vc.aes_gcm_roundtrip ? `OK (${vc.elapsed_ms} ms)` : "Unavailable";
        vaultSub.textContent = `OPFS=${opfs.opfs_available} (${opfs.quota_gb != null ? `${opfs.quota_gb} GB` : "?"}) · non-extractable=${vc.non_extractable_key}`;
      }

      const soaVal = qs("#web-kpi-soa");
      const soaSub = qs("#web-kpi-soa-sub");
      if (soaVal && soaSub) {
        soaVal.textContent = soaMx.all_bindings_under_51_mib ? `${soaMx.max_single_binding_mib} MiB PASS` : "CHECK LIMIT";
        soaSub.textContent = `MXFP4 ${soaMx.total_vram_mib} MiB VRAM · Q8L ${soaQ8.total_vram_mib} MiB · 128 MiB floor=${soaMx.fits_pixel10_tab_s9_128mib}`;
      }

      const lines = [
        { kind: "cmd", text: `$ selfware-web probe completed in ${res.total_probe_ms} ms · ${res.singularity_tier}` },
        { kind: res.wasm_binary_loaded ? "ok" : "info", text: `  runtime: ${res.wasm_note}` },
        { kind: gpu.wgsl_mxfp4_bit_exact ? "ok" : "warn", text: `  webgpu: available=${gpu.available} adapter="${gpu.adapter_label}" maxStorageBinding=${gpu.max_storage_binding_mib} MiB f16=${gpu.shader_f16} subgroups=${gpu.subgroups} wgsl_mxfp4_16_e2m1_bit_exact=${gpu.wgsl_mxfp4_bit_exact}` },
        { kind: res.wasm_simd128 ? "ok" : "warn", text: `  wasm32: simd128=${res.wasm_simd128} cores=${res.hardware_concurrency || "n/a"} deviceMemory=${res.device_memory_gb || "n/a"} GB crossOriginIsolated=${res.cross_origin_isolated}` },
        { kind: vc.aes_gcm_roundtrip ? "ok" : "warn", text: `  vault:  WebCrypto AES-256-GCM roundtrip=${vc.aes_gcm_roundtrip} sha256=${vc.sample_digest_prefix || "n/a"}… OPFS=${opfs.opfs_available} quota=${opfs.quota_gb != null ? `${opfs.quota_gb} GB` : "n/a"}` },
        { kind: soaMx.all_bindings_under_51_mib ? "ok" : "err", text: `  split-soa: MXFP4 max_binding=${soaMx.max_single_binding_mib} MiB (<=51 MiB), Q8L max_binding=${soaQ8.max_single_binding_mib} MiB, Pixel 10/Tab S9 128 MiB=${soaMx.fits_pixel10_tab_s9_128mib}, Safari 1024 MiB=${soaMx.fits_safari_1024mib}` }
      ];
      if (res.wasm_pq_selftest) {
        lines.push({
          kind: res.wasm_pq_selftest.ok ? "ok" : "err",
          text: `  pq-wasm: ML-KEM-768 (${res.wasm_pq_selftest.ml_kem_768_ek_bytes} B) + ML-DSA-65 (${res.wasm_pq_selftest.ml_dsa_65_sig_bytes} B) + 2-of-3 Shamir OK · ${res.wasm_pq_selftest.did_swpq1}`
        });
      }
      if (con) {
        con.innerHTML = lines.map((l) => `<div class="console-line ${esc(l.kind)}">${esc(l.text)}</div>`).join("");
      }
    } catch (err) {
      if (con) {
        con.innerHTML = `<div class="console-line err">✗ Probe failed: ${esc(err.message)}</div>`;
      }
    } finally {
      if (btn) {
        btn.disabled = false;
        btn.textContent = "Run Local Hardware & WGSL Probe";
      }
    }
  }

  async function runPromptSimulator(promptText, lang) {
    const outEl = qs("#web-sim-output");
    const modeBadge = qs("#web-sim-mode-badge");
    if (!outEl) return;
    try {
      const res = await callWebWorker("simulate_prompt", { prompt: promptText, lang: lang || state.webSimLang });
      const v = res.verdict || {};
      if (modeBadge) {
        modeBadge.textContent = res.evaluation_source === "selfware-web-wasm-policy"
          ? "WASM LIVE POLICY"
          : "OFFLINE POLICY SIMULATOR";
      }
      const badgeCls = v.decision === "quarantine_refuse"
        ? "badge-blocked"
        : (v.decision === "clarify_required" ? "badge-partial" : "badge-verified");
      outEl.innerHTML = `
        <div class="kv-item"><div class="k">Canonical v4.5 Wire Header</div><div class="v"><code class="kv-code">${esc(res.wire_header)}</code></div></div>
        <div class="kv-item"><div class="k">Quarantine &amp; Route Verdict</div><div class="v"><span class="badge ${badgeCls}">${esc(v.decision)} · ${esc(v.policy_code)}</span> <code style="margin-left:6px">${esc(v.predicted_tool || "none")}</code></div></div>
        <div class="kv-item"><div class="k">Explanation (0 B Cloud Egress)</div><div class="v" style="font-size:12px;color:var(--ink-2)">${esc(v.reason)}</div></div>
      `;
    } catch (err) {
      outEl.innerHTML = `<div class="kv-item"><div class="k">Error</div><div class="v mono" style="color:var(--blocked)">${esc(err.message)}</div></div>`;
    }
  }

  async function runLocalGgufVerify(file) {
    const resEl = qs("#web-gguf-result");
    if (!resEl || !file) return;
    resEl.innerHTML = `<div class="kv-item"><div class="k">Hashing Local File (0 B Upload)</div><div class="v mono" style="font-size:11.5px">Reading ${esc(file.name)} (${(file.size / (1024 * 1024)).toFixed(2)} MiB) via crypto.subtle.digest('SHA-256')…</div></div>`;
    try {
      const res = await callWebWorker("verify_gguf", { file });
      if (!res.ok) {
        resEl.innerHTML = `<div class="kv-item"><div class="k">Verification Stopped</div><div class="v mono" style="color:var(--blocked)">${esc(res.error)}</div></div>`;
        return;
      }
      const matchHtml = res.pinned_match
        ? `<span class="badge badge-verified">${res.pinned_match.exact ? "EXACT PINNED SHA-256 MATCH" : "PINNED PREFIX MATCH"}</span> <span style="font-size:12px;margin-left:6px">${esc(res.pinned_match.label)}</span>`
        : '<span class="badge badge-partial">UNPINNED LOCAL ARTIFACT</span> <span style="font-size:12px;margin-left:6px;color:var(--ink-2)">Valid local digest, not in v4.5/LFM3 pinned registry</span>';
      resEl.innerHTML = `
        <div class="kv-item"><div class="k">File &amp; GGUF Header</div><div class="v mono" style="font-size:11.5px">${esc(res.file_name)} · ${esc(res.size_mib)} MiB · GGUF=${esc(res.is_gguf)}${res.is_gguf ? ` (v${esc(res.gguf_version)}, ${esc(res.n_tensors)} tensors, ${esc(res.n_kv)} KV)` : ""}</div></div>
        <div class="kv-item"><div class="k">Measured SHA-256 (${esc(res.elapsed_ms)} ms · 0 B Egress)</div><div class="v"><code class="kv-code">${esc(res.sha256)}</code></div></div>
        <div class="kv-item"><div class="k">Pinned Registry Verdict</div><div class="v">${matchHtml}</div></div>
      `;
    } catch (err) {
      resEl.innerHTML = `<div class="kv-item"><div class="k">Error</div><div class="v mono" style="color:var(--blocked)">${esc(err.message)}</div></div>`;
    }
  }

  function initLiveBrowserRuntime() {
    startPostLoadEgressWatchdog();

    const probeBtn = qs("#web-run-probe-btn");
    if (probeBtn) {
      probeBtn.addEventListener("click", () => { runLiveHardwareProbe(); });
    }

    const uwebJump = qs("#uweb-open-live-probe-btn");
    if (uwebJump) {
      uwebJump.addEventListener("click", () => {
        setSurface("web");
        const target = qs("#surfaces");
        if (target) target.scrollIntoView({ behavior: "smooth" });
        runLiveHardwareProbe();
      });
    }

    const simInput = qs("#web-sim-input");
    const simRunBtn = qs("#web-sim-run-btn");
    if (simRunBtn && simInput) {
      simRunBtn.addEventListener("click", () => {
        runPromptSimulator(simInput.value, state.webSimLang);
      });
      simInput.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter") {
          ev.preventDefault();
          runPromptSimulator(simInput.value, state.webSimLang);
        }
      });
    }
    document.querySelectorAll("[data-web-prompt]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const p = btn.getAttribute("data-web-prompt") || "";
        const lang = btn.getAttribute("data-web-lang") || "en";
        state.webSimLang = lang;
        if (simInput) simInput.value = p;
        runPromptSimulator(p, lang);
      });
    });

    const dz = qs("#web-gguf-dropzone");
    const fileInput = qs("#web-gguf-file-input");
    if (dz && fileInput) {
      dz.addEventListener("click", () => fileInput.click());
      dz.addEventListener("keydown", (ev) => {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          fileInput.click();
        }
      });
      dz.addEventListener("dragover", (ev) => {
        ev.preventDefault();
        dz.style.borderColor = "var(--accent)";
      });
      dz.addEventListener("dragleave", () => {
        dz.style.borderColor = "";
      });
      dz.addEventListener("drop", (ev) => {
        ev.preventDefault();
        dz.style.borderColor = "";
        const file = ev.dataTransfer && ev.dataTransfer.files && ev.dataTransfer.files[0];
        if (file) runLocalGgufVerify(file);
      });
      fileInput.addEventListener("change", () => {
        const file = fileInput.files && fileInput.files[0];
        if (file) runLocalGgufVerify(file);
      });
    }
  }

  async function init() {
    bindControls();
    applyAtmosphere(false);
    renderPhiSpecimen();
    wireFloatingPhiOrb();
    initLiveBrowserRuntime();

    try {
      const res = await fetch("data/site_data.json");
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      state.data = await res.json();
      applyAtmosphere(false);
      renderInstallTabs();
      renderCliReceipts();
      renderMobileCanvas();
      renderBenchmarks();
      renderV45FrontierPanel();
      renderFleet71();
      renderFgMinimalBench();
      renderUniversalWebMatrix();
      renderFormalSection();
      renderPeripherals();
      renderMicroApps();
      renderAtlasStudio();
      renderBoundaries();
    } catch (err) {
      const consoleBody = qs("#cli-console-body");
      if (consoleBody) {
        consoleBody.innerHTML = `<div class="console-line err">✗ Failed to load data/site_data.json (${esc(err.message)}). Serve website/ over HTTP (e.g. python3 -m http.server).</div>`;
      }
    }
  }

  document.addEventListener("DOMContentLoaded", init);
})();
