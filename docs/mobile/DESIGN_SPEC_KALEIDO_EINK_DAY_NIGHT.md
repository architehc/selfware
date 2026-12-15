# Neo-Archival Color E-Ink Design Specification: Kaleido Archival Day & Nocturne Intaglio Night

**Document ID:** `SW-MOBILE-DS-KALEIDO-0917`  
**Branch Target:** `release/v0.9.17-mobile`  
**Themes:** `kaleido_archival_day` (*Kaleido Archival Day*) · `nocturne_intaglio_night` (*Nocturne Intaglio Night*)  
**Verification Engine:** `scripts/design_system_kaleido_archival_day.py` (100% Python 3.9+ standard library)

---

## 1. Design Brief & Aesthetic North Star

> *"Two really good designs — one for day, one for night — E-Ink kind of with colors style, sharp edges; it looks antique, yet it is brand new."*

Modern AI and SaaS mobile interfaces suffer from convergent visual homogenization ("SaaS glass-pill slop"): `16px–28px` bubbly rounded cards, `9999px` pill chips, Gaussian `backdrop-filter: blur(...)` sheets, translucent alpha gradients, and oversaturated `#00FF88` / `#6366F1` neon accents. Beyond looking disposable, those tropes actively degrade legibility and trigger severe microcapsule waveform ghosting on reflective Color E-Ink and low-refresh LTPO displays.

Selfware Mobile establishes a sovereign visual language rooted in **Neo-Archival Color E-Ink**: the fusion of **1890s letterpress bookmaking, cartographic double-entry ledgers, and Swiss horological instrumentation** with **2027 300-PPI Gallery-3 / Kaleido-3 Color E-Ink physics** and post-quantum silicon sovereignty (`ML-DSA-65`, `127.0.0.1` local inference, `0 B` cloud egress).

Every screen reads like a freshly struck archival plate on warm cotton-rag paper by day and an inked copperplate intaglio etching by night — antique in proportion, permanence, and craft, yet unmistakably brand new in precision and silicon telemetry.

---

## 2. Evaluation of the 4 Neo-Archival Color E-Ink Candidate Studies

Four formal design studies were prototyped and scored across five hardware and ergonomic axes:
1. **300-PPI E-Ink Optical Crispness** (zero sub-pixel haloing, zero Gaussian alpha ghosting)
2. **WCAG 2.1 AAA Contrast Margin** (`>= 7.0:1` body/stamps, `>= 14.0:1` primary iron-gall ink, `>= 3.0:1` WCAG 1.4.11 UI rules)
3. **Kaleido-3 / Gallery-3 Mineral Gamut Harmony** (zero neon sRGB `255` primaries; passive Color Filter Array saturation `<= 0.68`)
4. **High-Density Telemetry Scanability** (`127.0.0.1` ports, INT4 KV-cache gauges, SHA3-256 ML-DSA-65 fingerprints)
5. **Tactile Instrument Authority** (`>= 48dp / 44pt` framed mechanical push-plates, unmistakable Selfware Fox Wax Seal identity)

### Candidate Study Matrix

| Study | Historical Lineage | Core Visual Grammar | Strengths | Standalone Limitation | Disposition |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **A. Florentine Letterpress Folio** | 1890s cotton-rag quarto printing & sealing-wax chancery | Warm `#F4EFE4` rag vellum, double-ruled outer borders, engraved Roman serif display heads, crimson cinnabar Fox Wax Seal, hard `2px` impression shadows | `17.06:1` iron-gall AAA legibility; extraordinary warmth and sovereign permanence | Pure book typography lacked dense horizontal instrumentation for live socket & RAM telemetry | **Adopted** as Day canvas, frame architecture, display serif register, and Fox Wax Seal centerpiece |
| **B. Swiss Horological Instrument** | Geneva marine chronometers & guilloché regulator dials | 60-tick radial minute rings, mitered `90°` corner L-brackets, chamfered `2px` blued-steel push-plates, segmented brass bar gauges | Surgical mechanical precision; instant glanceability for Pomodoro cadences and memory gauges | Slightly clinical without Study A's cotton-rag paper warmth and sealing-wax ceremony | **Adopted** for chronometer dial, mitered brackets, `2px` chamfered push-plates, and brass gauges |
| **C. Kyoto Mineral Woodblock** | *Washi* natural mineral impressions (cinnabar, malachite, Prussian indigo, yellow ochre) | Desaturated earth/mineral pigments (`sRGB chroma <= 0.52`, Kaleido-3 CFA HSV `<= 0.62`), rectangular block-printed verification stamps (`0 B CLOUD`, `SEALED ON SILICON`) | Best-in-class passive Color E-Ink CFA reflectance; zero neon eye fatigue in direct sunlight | Vertical woodblock cartouches were less compact for IPv4 `:8787` / `:11434` endpoint rows | **Adopted** as the 4-pigment Kaleido Mineral Palette and rectangular verification stamps |
| **D. Venetian Cartographic Ledger** | Double-entry mercantile registers & engraved notary indentures | Strict `0px` orthogonal cell grids, tabular lining monospace registers, guilloché security borders for cryptographic fingerprints | Unmatched structural clarity for endpoint firewall tables (`[DENY]`) and 256-bit PQ key blocks | Too dense for the calm, voice-first Home launch folio without Study A's negative space | **Adopted** for Screen 2 Endpoint Ledger, Screen 3 Chronicle Checklist, and Screen 4 PQ Certificate |

### Winning Synthesis: The Day / Night Sovereign Pair

Rather than picking a single monoculture study, the winning architecture synthesizes the structural strengths of all four studies into a matched physical pair governed by identical **Zero-Pill Sharp-Edge Geometry Laws**:

1. **Day Mode — `kaleido_archival_day` ("Kaleido Archival Day")**  
   Engineered for daylight, ambient office light, and reflective 300-PPI E-Ink panels. Pairs warm cotton-rag vellum (`#F4EFE4` / `#FAF7F0`) with iron-gall black ink (`#161513`, **`17.06:1` WCAG AAA**) and four deep mineral pigments (**Cinnabar Wax `#A62B22`**, **Prussian Cobalt `#19445C`**, **Verdigris Patina `#1E5647`**, **Ochre Brass `#6E4B11`**) that carry crisp light vellum/paper ink at **`7.02:1` to `9.70:1` WCAG AAA**.
2. **Night Mode — `nocturne_intaglio_night` ("Nocturne Intaglio Night")**  
   Engineered for dark environments, amber front-lit E-Ink, and zero-halation OLED night reading. Inverts the physical metaphor from *letterpress ink struck onto cotton rag* to *engraved bone & gilt lines etched into blackened copperplate slate* (`#0E1012` / `#14171A` ground, `#EDE6D6` warm bone ink at **`14.47:1` WCAG AAA**, `#D4A857` burnished gilt brass at **`8.17:1` AAA**, `#68B59E` oxidized jade verdigris at **`7.45:1` AAA**, `#78A9C9` nocturnal cobalt etch at **`7.13:1` AAA**, and `#D96B62` carmine seal accent at **`5.34:1` AA+**). Every coordinate, `0px`/`2px` corner radius, double-hairline frame, and hard `2px, 2px, 0px` offset shadow remains bit-for-bit invariant across Day and Night.

---

## 3. Physics of 2027 300-PPI Gallery-3 & Kaleido-3 Color E-Ink

Designing for Color E-Ink physics imposes constructive constraints that simultaneously produce timeless graphic design on OLED/LCD hardware:

1. **Electrophoretic Microcapsule Binary Edge Sharpness:**  
   E Ink Carta 1300 (300 PPI monochrome layer) and Kaleido-3 (150 PPI RGBW Color Filter Array laminated over 300 PPI monochrome) resolve integer-aligned `1px` and `2px` orthogonal rules with razor clarity, whereas diagonal anti-aliased pills (`border-radius: 16px`) and soft drop shadows (`box-shadow: 0 12px 32px rgba(0,0,0,0.12)`) force 16-level grayscale halftoning and muddy CFA fringe artifacts.
2. **Zero Waveform Ghosting (Ban on Alpha Blur & Glassmorphism):**  
   Translucent `backdrop-filter: blur(...)` layers require continuous partial-refresh grayscale updates that leave ghost trails on Gallery-3 / Kaleido-3 panels and waste GPU composite bandwidth on mobile SoCs. Opaque vellum plates (`#FAF7F0`, `#EAE3D2`) with hard `0px`-blur ink shadows update cleanly in a single deterministic regional LUT pass (`DU` / `GC16`).
3. **Reflective CFA Mineral Gamut Discipline:**  
   Because Kaleido-3 reflects ambient light through passive micro-filters with an ~18% front-sheet cotton-vellum Fresnel floor ($C_{\text{CFA}} = 0.82 \cdot C_{\text{pigment}} + 0.18 \cdot C_{\text{vellum}}$), neon sRGB primaries clip unnaturally on OLED while collapsing unpredictably on E-Ink. Restricting all mineral pigments to **sRGB Chroma $\le 0.52$** and **Kaleido-3 CFA Optical HSV Saturation $\le 0.68$** (with zero RGB channel at `255`) ensures near-identical chromatic dignity across E-Ink, TrueTone LCD, and LTPO OLED.

---

## 4. Zero-Pill Sharp-Edge Geometry Laws (Normative Rules)

All mobile views, stylesheets, SwiftUI/Compose components, and HTML previews in the Neo-Archival theme family **MUST** pass automated lint verification against five laws:

### Law 1 — Strict `{0px, 2px}` Corner Radius Domain (Zero-Pill Rule)
* **`0px` (`corner_radius_px = 0`):** Mandatory for outer folio frames, status bars, tabular ledger tables, cells, verification stamps (`0 B CLOUD`, `[DENY]`, `SEALED ON SILICON`), gauge tracks, checkboxes, and cryptographic certificate indentures.
* **`2px` (`corner_radius_px = 2`):** Permitted **exclusively** on chamfered tactile action push-plates (primary and secondary buttons) to replicate a `45°` machined brass die bevel.
* **Hard Ban:** Any `border-radius > 2px` — and specifically SaaS rounded cards (`>= 8px`) or pill capsules (`999px` / `50%` on rectangular controls) — is rejected by `lint_kaleido_archival_css()`.

### Law 2 — Double-Hairline Architectural Borders & Mitered Corner Brackets
* Primary folio sheets and sovereign certificates use a 4-pixel compound architectural rule:
  1. **Outer Rule:** `1px solid #181614` (deep iron-gall border ink, `16.87:1` contrast on `#FAF7F0`)
  2. **Vellum Air-Gap:** `2px solid #F4EFE4` (`canvas_vellum` breathing channel)
  3. **Inner Rule:** `1px solid #8A8170` (fine architectural inner rule, `3.60:1` on `#FAF7F0`)
* Interactive control plates and ledger cells use `1px` or `2px` `#1B1917` (`rule_sharp`, `16.38:1`) or `#756D5E` (`rule_hairline`, `4.78:1` WCAG 1.4.11 compliant).
* Instrument chambers (horological chronometer dial and post-quantum notary seal) are anchored at all four `90°` corners by **Mitered L-Brackets** (`10px × 10px` arms, `2px` stroke `#1B1917`).

### Law 3 — Hard `2px, 2px, 0px` Letterpress Offset Ink Shadows (Zero Blur)
* Tactile action plates cast a crisp, binary offset shadow:
  ```css
  box-shadow: 2px 2px 0px #161513;
  ```
* On press (`:active`), the plate translates `(+2px, +2px)` into its own impression and collapses `box-shadow` to `0px 0px 0px #161513`, delivering mechanical push-button latch feedback with zero intermediate blur frames.
* **Hard Ban:** `backdrop-filter`, `filter: blur(...)`, and any `box-shadow` with `blur-radius > 0px`.

### Law 4 — Dual-Register Archival Typography
* **Display & Editorial Register (Engraved Roman Serif):**  
  `"Iowan Old Style", "Palatino Linotype", "Book Antiqua", Georgia, serif` — set in tracked Roman capitals (`letter-spacing: 0.06em–0.12em`, `line-height: 1.18`) for folio mastheads, `"SPEAK TO BECOME ANY INSTRUMENT"`, and certificate titles.
* **Telemetry & Cryptographic Register (Tabular Lining Monospace):**  
  `"SF Mono", "JetBrains Mono", ui-monospace, Menlo, Consolas, monospace` with `font-variant-numeric: tabular-nums lining-nums` for `127.0.0.1` ports, INT4 KV-cache byte gauges, `MM:SS` chronometer readouts, and `SHA3-256` / `ML-DSA-65` key blocks.

### Law 5 — Framed Tactile Tap Plates (`>= 48dp / 44pt`)
* Every interactive target must be a visibly framed rectangular plate with `min-height: 48px` (`48dp` Android / `>= 44pt` iOS), `min-width: 48px`, explicit `1px–2px` border rule, and `>= 8px` orthogonal separation between adjacent plates. Borderless floating text links are prohibited for primary/secondary actions.

---

## 5. Measured Token Specification & WCAG 2.1 Audit

All contrast ratios below are computed directly via the normative W3C WCAG 2.1 relative luminance equation ($L = 0.2126 R_{\text{lin}} + 0.7152 G_{\text{lin}} + 0.0722 B_{\text{lin}}$, $CR = (L_{\max} + 0.05)/(L_{\min} + 0.05)$) and verified continuously in `verify_kaleido_day_tokens()`.

### 5.1 Primary Day Palette — `kaleido_archival_day` ("Kaleido Archival Day")

| Token Role | Token Key | Hex | Relative Luminance $L$ | Paired Reference | Measured Contrast | Target Gate | Status |
| :--- | :--- | :--- | :---: | :--- | :---: | :---: | :---: |
| Cotton Rag Ground | `canvas_vellum` | `#F4EFE4` | `0.8655` | `ink_primary` `#161513` | **`15.91:1`** | `>= 14.0:1` AAA | PASS |
| Primary Folio Plate | `plate_surface` | `#FAF7F0` | `0.9306` | `ink_primary` `#161513` | **`17.06:1`** | `>= 14.8:1` AAA | PASS |
| Recessed Ledger Cell | `plate_alt` | `#EAE3D2` | `0.7717` | `ink_primary` `#161513` | **`14.27:1`** | `>= 12.0:1` AAA | PASS |
| Iron-Gall Primary Ink | `ink_primary` | `#161513` | `0.0075` | `plate_surface` `#FAF7F0` | **`17.06:1`** | `>= 14.8:1` AAA | PASS |
| Walnut Gall Secondary Ink | `ink_secondary` | `#3D3932` | `0.0414` | `plate_surface` `#FAF7F0` | **`10.73:1`** | `>= 9.4:1` AAA | PASS |
| Structural Grid Rule | `rule_sharp` | `#1B1917` | `0.0099` | `plate_surface` `#FAF7F0` | **`16.38:1`** | `>= 13.5:1` AAA | PASS |
| UI Control Hairline | `rule_hairline` | `#756D5E` | `0.1550` | `plate_surface` `#FAF7F0` | **`4.78:1`** | `>= 3.8:1` (1.4.11) | PASS |
| Double-Frame Outer Ink | `arch_outer_ink` | `#181614` | `0.0081` | `plate_surface` `#FAF7F0` | **`16.87:1`** | `>= 14.0:1` | PASS |
| Double-Frame Inner Rule | `arch_inner_rule` | `#8A8170` | `0.2225` | `plate_surface` `#FAF7F0` | **`3.60:1`** | `>= 3.0:1` (1.4.11) | PASS |

### 5.2 Kaleido Color E-Ink Mineral Pigments (Day)

| Pigment Token | Hex | Semantic Role | sRGB Chroma | Kaleido-3 CFA HSV $S$ | Raw sRGB HSV $S$ | Contrast vs `#FAF7F0` | Paired Ink on Fill | Paired Ink Contrast |
| :--- | :--- | :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| `cinnabar_wax` | `#A62B22` | Selfware Fox Wax Seal vermilion & `[DENY]` firewall seal | `0.5176` | **`0.6172`** (`<= 0.68`) | `0.7952` (no `255` ch.) | **`6.56:1`** (`>= 5.8:1`) | `#FFFFFF` (`#FAF7F0`) | **`7.02:1` AAA** (`6.56:1`) |
| `prussian_cobalt` | `#19445C` | Primary chamfered action plate fill & `[BOUND]` socket badge | `0.2627` | **`0.4469`** (`<= 0.68`) | `0.7283` (no `255` ch.) | **`9.70:1` AAA** | `#FAF7F0` | **`9.70:1` AAA** (`>= 8.9:1`) |
| `verdigris_patina` | `#1E5647` | Verified `0 B CLOUD`, `[ACTIVE]` & `SEALED ON SILICON` stamp | `0.2196` | **`0.3965`** (`<= 0.68`) | `0.6512` (no `255` ch.) | **`7.92:1` AAA** | `#FAF7F0` | **`7.92:1` AAA** (`>= 7.6:1`) |
| `ochre_brass` | `#6E4B11` | Thermal/RAM brass bar gauge, horological collet & `[STANDBY]` | `0.3647` | **`0.5901`** (`<= 0.68`) | `0.8455` (no `255` ch.) | **`7.33:1` AAA** | `#FAF7F0` | **`7.33:1` AAA** (`>= 7.2:1`) |

> **Colorimetric Note (Measured vs. Estimated):** Both `sRGB Chroma` ($\max(R,G,B)-\min(R,G,B) \in [0.2196, 0.5176]$) and the physically reflected `Kaleido-3 CFA Optical HSV Saturation` ($S_{\text{CFA}} \in [0.3965, 0.6172]$, accounting for the 18% passive vellum Fresnel floor) sit strictly below the `0.68` E-Ink saturation ceiling. Raw dark-value sRGB HSV saturation ($S_{\text{HSV}} = \text{Chroma}/V \in [0.6512, 0.8455]$) is slightly higher solely because dark WCAG AAA fills divide by small $V \in [0.34, 0.65]$; critically, every pigment caps $\max(R,G,B) \le 166/255$, eliminating digital neon glare completely.

### 5.3 Companion Night Reference — `nocturne_intaglio_night` ("Nocturne Intaglio Night")

| Token Key | Hex | Semantic Role | Paired Reference | Measured Contrast |
| :--- | :--- | :--- | :--- | :---: |
| `canvas_slate` | `#0E1012` | Lampblack outer copperplate ground | `bone_ink` `#EDE6D6` | **`15.33:1` AAA** |
| `plate_obsidian` | `#14171A` | Primary intaglio folio plate | `bone_ink` `#EDE6D6` | **`14.47:1` AAA** |
| `bone_ink` | `#EDE6D6` | Engraved warm parchment primary ink | `plate_obsidian` `#14171A` | **`14.47:1` AAA** |
| `silverpoint_secondary` | `#B9B09F` | Secondary silverpoint telemetry ink | `plate_obsidian` `#14171A` | **`8.37:1` AAA** |
| `rule_intaglio` | `#D8CFB8` | Primary structural grid rule | `plate_obsidian` `#14171A` | **`11.60:1` AAA** |
| `rule_hairline_night` | `#6E685C` | Non-text UI hairline border | `plate_obsidian` `#14171A` | **`3.25:1` (1.4.11)** |
| `gilt_brass` | `#D4A857` | Primary intaglio action plate (`#14171A` ink) & brass ticks | `plate_obsidian` `#14171A` | **`8.17:1` AAA** |
| `jade_verdigris_night` | `#68B59E` | Nocturnal `0 B CLOUD` & silicon seal ink/stamp | `plate_obsidian` `#14171A` | **`7.45:1` AAA** |
| `cobalt_etch_night` | `#78A9C9` | Local socket active indicator (`127.0.0.1`) | `plate_obsidian` `#14171A` | **`7.13:1` AAA** |
| `carmine_wax_night` | `#D96B62` | Illuminated Fox Wax Seal relief & `[DENY]` stamp | `plate_obsidian` `#14171A` | **`5.34:1` AA+** |

---

## 6. Four-Screen Sovereign Showcase Architecture (`1800 × 1160`)

The reference renderer (`scripts/design_system_kaleido_archival_day.py`) renders four full-height mobile hardware viewports (`390 × 908` logical inner screen inside `410 × 944` sharp machined reader bezels) side-by-side onto an `1800 × 1160` cotton-rag folio sheet, accompanied by a strict-CSP (`default-src 'none'; style-src 'unsafe-inline'`) self-contained HTML/SVG folio (`kaleido_day_preview.html`):

1. **Screen 1 — Archival Fox Wax-Seal Home Folio (`FIG. 01 // HOME FOLIO`)**
   * Compound double-hairline frame (`1px #181614` + `2px #F4EFE4` + `1px #8A8170`) with mitered corner brackets.
   * `0 B CLOUD` Verdigris Patina (`#1E5647`) verification stamp in top kicker bar.
   * Supersampled crimson Cinnabar Wax (`#A62B22`) octagonal/scalloped **Selfware Fox Wax Seal** with `#FFFFFF` (`7.02:1` AAA) geometric relief head and concentric engraved brass ring.
   * Engraved Roman Serif statement: **`"SPEAK TO BECOME / ANY INSTRUMENT"`**.
   * 2×2 sharp `0px` quick-instrument ledger (`VOICE STUDIO`, `LOCAL STACK`, `CHRONOMETER`, `PQ NOTARY`), engraved acoustic meter strip, and hard-shadowed `2px`-chamfered Prussian Cobalt (`#19445C`) **`[ INVOKE VOICE INSTRUMENT ]`** plate (`>= 48dp`).
2. **Screen 2 — Endpoint & Local-Stack Enablement Ledger (`FIG. 02 // STACK LEDGER`)**
   * Strict `0px` double-entry socket table auditing:
     * `127.0.0.1:8787 RUST` -> Verdigris `[ACTIVE]`
     * `127.0.0.1:11434 OLLAMA` -> Prussian Cobalt `[BOUND]`
     * `OPENROUTER ZDR` -> Cinnabar Wax `[DENY]`
     * `192.168.1.44:9443 MTLS` -> Ochre Brass `[STANDBY]`
   * Segmented Ochre Brass (`#6E4B11`) + Prussian Cobalt (`#19445C`) unified RAM & 4-bit KV-cache bar gauges (`WEIGHTS INT4`, `4-BIT KV CACHE`, `THERMAL HEADROOM`).
   * Tactile Prussian Cobalt **`[ 1-TAP SPAWN STACK ]`** push-plate (`>= 48dp`, `2px, 2px, 0px` hard shadow).
3. **Screen 3 — Horological Pomodoro & Daily Field Chronicle (`FIG. 03 // CHRONOMETER`)**
   * Mitered-corner dial chamber containing a supersampled **60-tick precision chronometer dial** with 5-minute iron-gall major indices, cardinal cinnabar markers, blued-steel minute hand, brass center collet, and tabular `18:42` readout.
   * Numbered `0px` Daily Field Chronicle checklist ledger (`01`–`04`) with square `0px` ink/verdigris checkmarks and dual `>= 48dp` horological push-plates (`[ ENGAGE 25:00 ]`, `[ LOG ENTRY ]`).
4. **Screen 4 — Post-Quantum ML-DSA-65 Sovereign Certificate (`FIG. 04 // PQ CERTIFICATE`)**
   * Ornate **guilloché geometric security border** (`0px` outer rule + diamond/chevron guilloché band + inner hairline) framing the `CRYSTALS-DILITHIUM / ML-DSA-65` hardware attestation.
   * Recessed `#EAE3D2` tabular monospace block displaying the 256-bit `SHA3-256` verifying key fingerprint (`7F4A:9C12:...`), key/signature byte sizes (`PK 1952 B | SIG 3309 B`), and zero-egress proof.
   * Official Verdigris Patina **`SEALED ON SILICON`** double-ruled notary stamp paired with a miniature Cinnabar Fox Wax Seal and **`[ VERIFY SIGNATURE OFFLINE ]`** plate.
