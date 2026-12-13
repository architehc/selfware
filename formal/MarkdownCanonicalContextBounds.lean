/-
  selfware mobile 4-file Sovereign Markdown Context (`INTENT.md`, `CANONICAL.md`,
  `CONTEXT.md`, `EVOLUTION_LOG.md`) & Canonical Data Engine — formal model,
  core Lean 4 only (no Mathlib).
  Check with: `lean MarkdownCanonicalContextBounds.lean` (scripts/check_formal.sh
  does, and compares the exported table with
  formal/markdown_canonical_context_table.json).

  Code modelled: Selfware Mobile's 4-file Sovereign Markdown Context
  (`INTENT.md`, `CANONICAL.md` fenced `swl-canonical` block, `CONTEXT.md`
  trusted/untrusted fences, `EVOLUTION_LOG.md`), canonical SI/ISO-4217 record
  normalizer, bounded on-device LLM retrieval projector (LFM3 600-token sweet
  spot and 1500-token local cap), and Private Singularity Bubble blueprint
  airlock exporter.

  What is proved (0 escape hatches):
  * MC1 Bijective `CANONICAL.md` round-trip (`parseCanonicalMd_renderCanonicalMd`,
        `parseCanonicalMd_ignores_surrounding_prose`, `renderCanonicalMd_injective`,
        `canonical_sculpt_roundtrip_zero_drift`): rendering any `CanonicalDoc`
        into fenced `swl-canonical` Markdown lines and parsing it back is an
        exact left inverse, invariant to surrounding human prose — proving zero
        drift between direct Markdown editing, voice sculpting, and 1-click
        suggestion chips.
  * MC2 Trusted vs. untrusted fence non-contamination
        (`untrusted_fence_never_elevates_to_trusted`,
        `untrusted_vision_ocr_excluded`, `untrusted_external_quote_excluded`,
        `extractExecutableRules_invariant_under_untrusted_injection`,
        `mergeTaint_untrusted_absorbs`, `combinedTaint_untrusted_of_mem`):
        no `untrustedVisionOcr` or `untrustedExternalQuote` block ever enters
        `extractExecutableRules`, injecting untrusted blocks anywhere in
        `CONTEXT.md` leaves extracted executable rules bit-for-bit identical,
        and untrusted taint strictly absorbs under `mergeTaint`.
  * MC3 Canonical structured data idempotence & determinism
        (`normalizeRecord_idempotent`, `canonical_records_sorted_dedup`,
        `canonicalizeTable_idempotent`): normalizing a `CanonicalRecord`
        (SI/ISO-4217 base unit scaling + strict key sorting + last-write-wins
        key deduplication) is idempotent, and `canonicalizeTable` yields a
        strictly ULID-ordered, ULID-deduplicated, fully normalized table —
        giving deterministic bytes for SHA-256 hashes, clean git diffs, and
        `ML-DSA-65` `.swzip` signatures.
  * MC4 Bounded local-LLM working memory & bubble-safe blueprint export
        (`context_window_within_budget`, `context_window_within_1500`,
        `context_window_within_lfm3_600`,
        `trusted_retrieval_window_within_budget_and_clean`,
        `export_blueprint_strips_private_context`,
        `export_blueprint_preserves_canonical_roundtrip`,
        `export_blueprint_idempotent`,
        `tryAirlockBlueprintExport_requires_consent_and_dlp`):
        `projectRetrievalWindow` strictly respects `1500`-token and LFM3
        `600`-token budgets, and `exportShareableBlueprint` always strips
        `contextMd`, `recordsEnc`, `evolutionLogMd`, and PII-tagged `intentMd`
        lines while preserving zero-egress `canonicalMd` and canonicalized demo
        seed data.
-/

namespace MarkdownCanonicalContext

/-! ## Shared Character-Level Parser Primitives (Core Lean 4) -/

/-- Strip an exact character prefix from a character list. -/
def stripPrefix : List Char → List Char → Option (List Char)
  | [], cs => some cs
  | p :: ps, c :: cs => if p == c then stripPrefix ps cs else none
  | _ :: _, [] => none

theorem stripPrefix_append (pfx rest : List Char) :
    stripPrefix pfx (pfx ++ rest) = some rest := by
  induction pfx with
  | nil => rfl
  | cons p ps ih => simp [stripPrefix, ih]

/-- Split a character list at the first occurrence of separator `sep`. -/
def splitOnce (sep : Char) : List Char → Option (List Char × List Char)
  | [] => none
  | c :: cs =>
    if c == sep then some ([], cs)
    else match splitOnce sep cs with
      | some (lhs, rhs) => some (c :: lhs, rhs)
      | none => none

theorem splitOnce_append (sep : Char) (lhs rhs : List Char) (hNoSep : sep ∉ lhs) :
    splitOnce sep (lhs ++ sep :: rhs) = some (lhs, rhs) := by
  induction lhs with
  | nil => simp [splitOnce]
  | cons c cs ih =>
    have hNe : c ≠ sep := fun hEq => hNoSep (hEq ▸ List.mem_cons_self ..)
    have hRest : sep ∉ cs := fun hMem => hNoSep (List.mem_cons_of_mem c hMem)
    simp only [List.cons_append, splitOnce, beq_iff_eq, hNe, ↓reduceIte, ih hRest]

/-- Any string whose `toList` starts with a different character cannot equal `target`. -/
theorem ne_of_head_char_ne {a b : String} {ca cb : Char} {ta tb : List Char}
    (ha : a.toList = ca :: ta) (hb : b.toList = cb :: tb) (hne : ca ≠ cb) : a ≠ b := by
  intro hEq
  rw [hEq] at ha
  rw [hb] at ha
  cases ha
  exact hne rfl

/-! ## MC1 — Bijective `CANONICAL.md` Fenced `swl-canonical` Codec -/

/-- All 10 canonical archetype families (`ArchetypeFamily` in Rust). -/
inductive ArchetypeFamily where
  | productivityTime
  | saasRevopsWork
  | financeLedgerPq
  | healthFitnessBio
  | journalCalmComms
  | mediaAudioCreative
  | travelMapsWeather
  | shoppingHomeLife
  | learningMusicStudy
  | iotHardwareDev
  deriving DecidableEq, Repr

def ArchetypeFamily.name : ArchetypeFamily → String
  | .productivityTime   => "productivity_time"
  | .saasRevopsWork     => "saas_revops_work"
  | .financeLedgerPq    => "finance_ledger_pq"
  | .healthFitnessBio   => "health_fitness_bio"
  | .journalCalmComms   => "journal_calm_comms"
  | .mediaAudioCreative => "media_audio_creative"
  | .travelMapsWeather  => "travel_maps_weather"
  | .shoppingHomeLife   => "shopping_home_life"
  | .learningMusicStudy => "learning_music_study"
  | .iotHardwareDev     => "iot_hardware_dev"

def parseArchetypeFamily : String → Option ArchetypeFamily
  | "productivity_time"    => some .productivityTime
  | "saas_revops_work"     => some .saasRevopsWork
  | "finance_ledger_pq"    => some .financeLedgerPq
  | "health_fitness_bio"   => some .healthFitnessBio
  | "journal_calm_comms"   => some .journalCalmComms
  | "media_audio_creative" => some .mediaAudioCreative
  | "travel_maps_weather"  => some .travelMapsWeather
  | "shopping_home_life"   => some .shoppingHomeLife
  | "learning_music_study" => some .learningMusicStudy
  | "iot_hardware_dev"     => some .iotHardwareDev
  | _                      => none

theorem parseArchetypeFamily_name (f : ArchetypeFamily) :
    parseArchetypeFamily f.name = some f := by
  cases f <;> rfl

theorem archetypeFamily_no_hash (f : ArchetypeFamily) : '#' ∉ f.name.toList := by
  cases f <;> decide

/-- Variant index `0..9` within each archetype family (`10 × 10 = 100` archetypes). -/
abbrev ArchetypeVariant := Fin 10

def variantDigitStr (v : ArchetypeVariant) : String :=
  match v.val with
  | 0 => "0"
  | 1 => "1"
  | 2 => "2"
  | 3 => "3"
  | 4 => "4"
  | 5 => "5"
  | 6 => "6"
  | 7 => "7"
  | 8 => "8"
  | _ => "9"

def parseVariantDigit : String → Option ArchetypeVariant
  | "0" => some ⟨0, by omega⟩
  | "1" => some ⟨1, by omega⟩
  | "2" => some ⟨2, by omega⟩
  | "3" => some ⟨3, by omega⟩
  | "4" => some ⟨4, by omega⟩
  | "5" => some ⟨5, by omega⟩
  | "6" => some ⟨6, by omega⟩
  | "7" => some ⟨7, by omega⟩
  | "8" => some ⟨8, by omega⟩
  | "9" => some ⟨9, by omega⟩
  | _   => none

theorem parseVariantDigit_wire (v : ArchetypeVariant) :
    parseVariantDigit (variantDigitStr v) = some v := by
  match v with
  | ⟨0, _⟩ | ⟨1, _⟩ | ⟨2, _⟩ | ⟨3, _⟩ | ⟨4, _⟩
  | ⟨5, _⟩ | ⟨6, _⟩ | ⟨7, _⟩ | ⟨8, _⟩ | ⟨9, _⟩ => rfl

/-- Canonical identifier for any of the 100 Selfware Mobile archetypes (`family#variant`). -/
structure ArchetypeTag where
  family : ArchetypeFamily
  variant : ArchetypeVariant
  deriving DecidableEq, Repr

def ArchetypeTag.wire (t : ArchetypeTag) : String :=
  t.family.name ++ "#" ++ variantDigitStr t.variant

/-- All 10 canonical OKLCH palette presets (`PalettePreset` in Rust). -/
inductive PaletteId where
  | midnightEmerald
  | warmPaper
  | tactilePlay
  | swissFinance
  | calmTimeline
  | brutalistInk
  | oledFocus
  | solarAmber
  | highLegibility
  | materialYouSeed
  deriving DecidableEq, Repr

def PaletteId.name : PaletteId → String
  | .midnightEmerald => "midnight_emerald"
  | .warmPaper       => "warm_paper"
  | .tactilePlay     => "tactile_play"
  | .swissFinance    => "swiss_finance"
  | .calmTimeline    => "calm_timeline"
  | .brutalistInk    => "brutalist_ink"
  | .oledFocus       => "oled_focus"
  | .solarAmber      => "solar_amber"
  | .highLegibility  => "high_legibility"
  | .materialYouSeed => "material_you_seed"

def parsePalette : String → Option PaletteId
  | "midnight_emerald"  => some .midnightEmerald
  | "warm_paper"        => some .warmPaper
  | "tactile_play"      => some .tactilePlay
  | "swiss_finance"     => some .swissFinance
  | "calm_timeline"     => some .calmTimeline
  | "brutalist_ink"     => some .brutalistInk
  | "oled_focus"        => some .oledFocus
  | "solar_amber"       => some .solarAmber
  | "high_legibility"   => some .highLegibility
  | "material_you_seed" => some .materialYouSeed
  | _                   => none

theorem parsePalette_name (p : PaletteId) : parsePalette p.name = some p := by
  cases p <;> rfl

/-- All 8 canonical typography genomes (`FontPairGenome` in Rust). -/
inductive FontGenomeId where
  | systemClean
  | softRounded
  | editorialSerif
  | studioGrotesk
  | terminalMono
  | swissFinance
  | highLegibility
  | compactPro
  deriving DecidableEq, Repr

def FontGenomeId.name : FontGenomeId → String
  | .systemClean    => "system_clean"
  | .softRounded    => "soft_rounded"
  | .editorialSerif => "editorial_serif"
  | .studioGrotesk  => "studio_grotesk"
  | .terminalMono   => "terminal_mono"
  | .swissFinance   => "swiss_finance"
  | .highLegibility => "high_legibility"
  | .compactPro     => "compact_pro"

def parseFont : String → Option FontGenomeId
  | "system_clean"    => some .systemClean
  | "soft_rounded"    => some .softRounded
  | "editorial_serif" => some .editorialSerif
  | "studio_grotesk"  => some .studioGrotesk
  | "terminal_mono"   => some .terminalMono
  | "swiss_finance"   => some .swissFinance
  | "high_legibility" => some .highLegibility
  | "compact_pro"     => some .compactPro
  | _                 => none

theorem parseFont_name (f : FontGenomeId) : parseFont f.name = some f := by
  cases f <;> rfl

/-- All 3 canonical layout spacing densities (`LayoutDensity` in Rust). -/
inductive DensityId where
  | compact
  | cozy
  | relaxedA11y
  deriving DecidableEq, Repr

def DensityId.name : DensityId → String
  | .compact     => "compact"
  | .cozy        => "cozy"
  | .relaxedA11y => "relaxed_a11y"

def parseDensity : String → Option DensityId
  | "compact"      => some .compact
  | "cozy"         => some .cozy
  | "relaxed_a11y" => some .relaxedA11y
  | _              => none

theorem parseDensity_name (d : DensityId) : parseDensity d.name = some d := by
  cases d <;> rfl

/-- All 3 canonical corner radius presets (`CornerRadiusPreset` in Rust). -/
inductive RadiusId where
  | sharp
  | soft
  | pillSoft
  deriving DecidableEq, Repr

def RadiusId.name : RadiusId → String
  | .sharp    => "sharp"
  | .soft     => "soft"
  | .pillSoft => "pill_soft"

def parseRadius : String → Option RadiusId
  | "sharp"     => some .sharp
  | "soft"      => some .soft
  | "pill_soft" => some .pillSoft
  | _           => none

theorem parseRadius_name (r : RadiusId) : parseRadius r.name = some r := by
  cases r <;> rfl

/-- All 7 canonical semantic layout slots (`SemanticSlotName` in Rust). -/
inductive SlotId where
  | heroKpi
  | primaryChart
  | quickAdd
  | filterBar
  | mainList
  | bottomCta
  | deviceHud
  deriving DecidableEq, Repr

def SlotId.name : SlotId → String
  | .heroKpi      => "hero_kpi"
  | .primaryChart => "primary_chart"
  | .quickAdd     => "quick_add"
  | .filterBar    => "filter_bar"
  | .mainList     => "main_list"
  | .bottomCta    => "bottom_cta"
  | .deviceHud    => "device_hud"

def parseSlot : String → Option SlotId
  | "hero_kpi"      => some .heroKpi
  | "primary_chart" => some .primaryChart
  | "quick_add"     => some .quickAdd
  | "filter_bar"    => some .filterBar
  | "main_list"     => some .mainList
  | "bottom_cta"    => some .bottomCta
  | "device_hud"    => some .deviceHud
  | _               => none

theorem parseSlot_name (s : SlotId) : parseSlot s.name = some s := by
  cases s <;> rfl

/-- Canonical structured-table column keys in `CANONICAL.md` schemas. -/
inductive SchemaFieldKey where
  | ulid
  | timestamp
  | title
  | amount
  | currency
  | category
  | quantity
  | unit
  | status
  | notes
  deriving DecidableEq, Repr

def SchemaFieldKey.name : SchemaFieldKey → String
  | .ulid      => "ulid"
  | .timestamp => "timestamp"
  | .title     => "title"
  | .amount    => "amount"
  | .currency  => "currency"
  | .category  => "category"
  | .quantity  => "quantity"
  | .unit      => "unit"
  | .status    => "status"
  | .notes     => "notes"

def parseSchemaFieldKey : String → Option SchemaFieldKey
  | "ulid"      => some .ulid
  | "timestamp" => some .timestamp
  | "title"     => some .title
  | "amount"    => some .amount
  | "currency"  => some .currency
  | "category"  => some .category
  | "quantity"  => some .quantity
  | "unit"      => some .unit
  | "status"    => some .status
  | "notes"     => some .notes
  | _           => none

theorem parseSchemaFieldKey_name (k : SchemaFieldKey) :
    parseSchemaFieldKey k.name = some k := by
  cases k <;> rfl

theorem schemaFieldKey_no_colon (k : SchemaFieldKey) : ':' ∉ k.name.toList := by
  cases k <;> decide

/-- Canonical typed column domains in `CANONICAL.md` schemas. -/
inductive ColumnType where
  | text
  | int
  | decimal
  | isoTimestamp
  | isoCurrency
  | siUnit
  | boolFlag
  deriving DecidableEq, Repr

def ColumnType.name : ColumnType → String
  | .text         => "text"
  | .int          => "int"
  | .decimal      => "decimal"
  | .isoTimestamp => "iso_timestamp"
  | .isoCurrency  => "iso_currency"
  | .siUnit       => "si_unit"
  | .boolFlag     => "bool_flag"

def parseColumnType : String → Option ColumnType
  | "text"          => some .text
  | "int"           => some .int
  | "decimal"       => some .decimal
  | "iso_timestamp" => some .isoTimestamp
  | "iso_currency"  => some .isoCurrency
  | "si_unit"       => some .siUnit
  | "bool_flag"     => some .boolFlag
  | _               => none

theorem parseColumnType_name (t : ColumnType) : parseColumnType t.name = some t := by
  cases t <;> rfl

/-- Single typed schema column in `CANONICAL.md`. -/
structure SchemaColumn where
  key : SchemaFieldKey
  colType : ColumnType
  deriving DecidableEq, Repr

def SchemaColumn.wire (c : SchemaColumn) : String :=
  c.key.name ++ ":" ++ c.colType.name

/-- Structured contents of the fenced `swl-canonical` block inside `CANONICAL.md`. -/
structure CanonicalDoc where
  archetypeTag : ArchetypeTag
  palette : PaletteId
  fontPair : FontGenomeId
  density : DensityId
  radius : RadiusId
  forbidNetworkEgress : Bool
  slots : List SlotId
  schemaColumns : List SchemaColumn
  deriving DecidableEq, Repr

/-- Render the interior lines of the `swl-canonical` fenced block. -/
def renderCanonicalBody (doc : CanonicalDoc) : List String :=
  [ "archetype: " ++ doc.archetypeTag.wire
  , "palette: " ++ doc.palette.name
  , "font_pair: " ++ doc.fontPair.name
  , "density: " ++ doc.density.name
  , "radius: " ++ doc.radius.name
  , "forbid_network_egress: " ++ (if doc.forbidNetworkEgress then "true" else "false")
  ]
  ++ doc.slots.map (fun s => "slot: " ++ s.name)
  ++ doc.schemaColumns.map (fun c => "col: " ++ c.wire)

/-- Render a complete `CANONICAL.md` file as Markdown lines with a fenced
    `swl-canonical` block. -/
def renderCanonicalMd (doc : CanonicalDoc) : List String :=
  ["# CANONICAL.md", "```swl-canonical"] ++ renderCanonicalBody doc ++ ["```"]

/-- Line parsers for each field in the fenced `swl-canonical` block. -/
def parseArchetypeLine (line : String) : Option ArchetypeTag :=
  match stripPrefix "archetype: ".toList line.toList with
  | none => none
  | some body =>
    match splitOnce '#' body with
    | none => none
    | some (famChars, varChars) =>
      match parseArchetypeFamily (String.ofList famChars),
            parseVariantDigit (String.ofList varChars) with
      | some fam, some var => some { family := fam, variant := var }
      | _, _ => none

def parsePaletteLine (line : String) : Option PaletteId :=
  match stripPrefix "palette: ".toList line.toList with
  | none => none
  | some rest => parsePalette (String.ofList rest)

def parseFontLine (line : String) : Option FontGenomeId :=
  match stripPrefix "font_pair: ".toList line.toList with
  | none => none
  | some rest => parseFont (String.ofList rest)

def parseDensityLine (line : String) : Option DensityId :=
  match stripPrefix "density: ".toList line.toList with
  | none => none
  | some rest => parseDensity (String.ofList rest)

def parseRadiusLine (line : String) : Option RadiusId :=
  match stripPrefix "radius: ".toList line.toList with
  | none => none
  | some rest => parseRadius (String.ofList rest)

def parseEgressLine : String → Option Bool
  | "forbid_network_egress: true"  => some true
  | "forbid_network_egress: false" => some false
  | _                              => none

def parseSlotLine (line : String) : Option SlotId :=
  match stripPrefix "slot: ".toList line.toList with
  | none => none
  | some rest => parseSlot (String.ofList rest)

def parseColLine (line : String) : Option SchemaColumn :=
  match stripPrefix "col: ".toList line.toList with
  | none => none
  | some body =>
    match splitOnce ':' body with
    | none => none
    | some (keyChars, typeChars) =>
      match parseSchemaFieldKey (String.ofList keyChars),
            parseColumnType (String.ofList typeChars) with
      | some k, some t => some { key := k, colType := t }
      | _, _ => none

theorem parseArchetypeLine_render (tag : ArchetypeTag) :
    parseArchetypeLine ("archetype: " ++ tag.wire) = some tag := by
  cases tag with
  | mk fam var =>
    unfold parseArchetypeLine ArchetypeTag.wire
    have hToList :
        ("archetype: " ++ (fam.name ++ "#" ++ variantDigitStr var)).toList =
          "archetype: ".toList ++ (fam.name.toList ++ '#' :: (variantDigitStr var).toList) := by
      simp [String.toList_append, List.append_assoc]
    simp only [hToList, stripPrefix_append, splitOnce_append '#' _ _ (archetypeFamily_no_hash fam),
      String.ofList_toList, parseArchetypeFamily_name, parseVariantDigit_wire]

theorem parsePaletteLine_render (p : PaletteId) :
    parsePaletteLine ("palette: " ++ p.name) = some p := by
  unfold parsePaletteLine
  simp only [String.toList_append, stripPrefix_append, String.ofList_toList, parsePalette_name]

theorem parseFontLine_render (f : FontGenomeId) :
    parseFontLine ("font_pair: " ++ f.name) = some f := by
  unfold parseFontLine
  simp only [String.toList_append, stripPrefix_append, String.ofList_toList, parseFont_name]

theorem parseDensityLine_render (d : DensityId) :
    parseDensityLine ("density: " ++ d.name) = some d := by
  unfold parseDensityLine
  simp only [String.toList_append, stripPrefix_append, String.ofList_toList, parseDensity_name]

theorem parseRadiusLine_render (r : RadiusId) :
    parseRadiusLine ("radius: " ++ r.name) = some r := by
  unfold parseRadiusLine
  simp only [String.toList_append, stripPrefix_append, String.ofList_toList, parseRadius_name]

theorem parseEgressLine_render (b : Bool) :
    parseEgressLine ("forbid_network_egress: " ++ (if b then "true" else "false")) = some b := by
  cases b <;> rfl

theorem parseSlotLine_render (s : SlotId) :
    parseSlotLine ("slot: " ++ s.name) = some s := by
  unfold parseSlotLine
  simp only [String.toList_append, stripPrefix_append, String.ofList_toList, parseSlot_name]

theorem parseColLine_render (c : SchemaColumn) :
    parseColLine ("col: " ++ c.wire) = some c := by
  cases c with
  | mk k t =>
    unfold parseColLine SchemaColumn.wire
    have hToList :
        ("col: " ++ (k.name ++ ":" ++ t.name)).toList =
          "col: ".toList ++ (k.name.toList ++ ':' :: t.name.toList) := by
      simp [String.toList_append, List.append_assoc]
    simp only [hToList, stripPrefix_append, splitOnce_append ':' _ _ (schemaFieldKey_no_colon k),
      String.ofList_toList, parseSchemaFieldKey_name, parseColumnType_name]

theorem parseSlotLine_col_none (suffix : String) :
    parseSlotLine ("col: " ++ suffix) = none := by
  unfold parseSlotLine
  rw [String.toList_append]
  have hCol : "col: ".toList = ['c', 'o', 'l', ':', ' '] := rfl
  have hSlot : "slot: ".toList = ['s', 'l', 'o', 't', ':', ' '] := rfl
  rw [hCol, hSlot]
  rfl

/-- Consume leading `slot:` lines, returning `(slots, remainingLines)`. -/
def parseSlotsPrefix : List String → List SlotId × List String
  | [] => ([], [])
  | line :: rest =>
    match parseSlotLine line with
    | some s =>
      let (more, rem) := parseSlotsPrefix rest
      (s :: more, rem)
    | none => ([], line :: rest)

/-- Consume all remaining `col:` lines; rejects any malformed trailing line. -/
def parseColsAll : List String → Option (List SchemaColumn)
  | [] => some []
  | line :: rest =>
    match parseColLine line, parseColsAll rest with
    | some c, some more => some (c :: more)
    | _, _ => none

theorem parseSlotsPrefix_render (slots : List SlotId) (cols : List SchemaColumn) :
    parseSlotsPrefix
      (slots.map (fun s => "slot: " ++ s.name) ++ cols.map (fun c => "col: " ++ c.wire)) =
      (slots, cols.map (fun c => "col: " ++ c.wire)) := by
  induction slots with
  | nil =>
    cases cols with
    | nil => rfl
    | cons c cs =>
      simp only [List.map_nil, List.nil_append, List.map_cons, parseSlotsPrefix,
        parseSlotLine_col_none]
  | cons s ss ih =>
    simp only [List.map_cons, List.cons_append, parseSlotsPrefix, parseSlotLine_render, ih]

theorem parseColsAll_render (cols : List SchemaColumn) :
    parseColsAll (cols.map (fun c => "col: " ++ c.wire)) = some cols := by
  induction cols with
  | nil => rfl
  | cons c cs ih =>
    simp only [List.map_cons, parseColsAll, parseColLine_render, ih]

/-- Parse the interior lines of a `swl-canonical` fenced block. -/
def parseCanonicalBody : List String → Option CanonicalDoc
  | lArch :: lPal :: lFont :: lDen :: lRad :: lEgress :: rest =>
    match parseArchetypeLine lArch,
          parsePaletteLine lPal,
          parseFontLine lFont,
          parseDensityLine lDen,
          parseRadiusLine lRad,
          parseEgressLine lEgress with
    | some arch, some pal, some fnt, some den, some rad, some egress =>
      let (slots, colLines) := parseSlotsPrefix rest
      match parseColsAll colLines with
      | some cols =>
        some {
          archetypeTag := arch
          palette := pal
          fontPair := fnt
          density := den
          radius := rad
          forbidNetworkEgress := egress
          slots := slots
          schemaColumns := cols
        }
      | none => none
    | _, _, _, _, _, _ => none
  | _ => none

theorem parseCanonicalBody_render (doc : CanonicalDoc) :
    parseCanonicalBody (renderCanonicalBody doc) = some doc := by
  cases doc with
  | mk arch pal fnt den rad egress slots cols =>
    simp only [renderCanonicalBody, List.cons_append, List.nil_append, parseCanonicalBody,
      parseArchetypeLine_render, parsePaletteLine_render, parseFontLine_render,
      parseDensityLine_render, parseRadiusLine_render, parseEgressLine_render,
      parseSlotsPrefix_render, parseColsAll_render]

/-- Collect lines inside an open fence until the closing triple-backtick line. -/
def takeUntilCloseFence : List String → Option (List String)
  | [] => none
  | line :: rest =>
    if line == "```" then some []
    else match takeUntilCloseFence rest with
      | some body => some (line :: body)
      | none => none

/-- Skip human prose lines until the opening `swl-canonical` fence, then collect
    the block body up to the closing fence. -/
def extractFenceBody : List String → Option (List String)
  | [] => none
  | line :: rest =>
    if line == "```swl-canonical" then takeUntilCloseFence rest
    else extractFenceBody rest

theorem takeUntilCloseFence_append (body after : List String) (hNoClose : "```" ∉ body) :
    takeUntilCloseFence (body ++ "```" :: after) = some body := by
  induction body with
  | nil => simp [takeUntilCloseFence]
  | cons line rest ih =>
    have hNe : line ≠ "```" := fun hEq => hNoClose (hEq ▸ List.mem_cons_self ..)
    have hRest : "```" ∉ rest := fun hMem => hNoClose (List.mem_cons_of_mem line hMem)
    simp only [List.cons_append, takeUntilCloseFence, beq_iff_eq, hNe, ↓reduceIte, ih hRest]

theorem extractFenceBody_append (prose body after : List String)
    (hNoOpen : "```swl-canonical" ∉ prose) (hNoClose : "```" ∉ body) :
    extractFenceBody (prose ++ "```swl-canonical" :: (body ++ "```" :: after)) = some body := by
  induction prose with
  | nil =>
    simp only [List.nil_append, extractFenceBody, beq_self_eq_true, ↓reduceIte]
    exact takeUntilCloseFence_append body after hNoClose
  | cons line rest ih =>
    have hNe : line ≠ "```swl-canonical" := fun hEq => hNoOpen (hEq ▸ List.mem_cons_self ..)
    have hRest : "```swl-canonical" ∉ rest := fun hMem => hNoOpen (List.mem_cons_of_mem line hMem)
    simp only [List.cons_append, extractFenceBody, beq_iff_eq, hNe, ↓reduceIte, ih hRest]

theorem prefix_ne_close_fence {pfx s : String} {c : Char} {tl : List Char}
    (hPfx : pfx.toList = c :: tl) (hNe : c ≠ '`') : pfx ++ s ≠ "```" := by
  have hL : (pfx ++ s).toList = c :: (tl ++ s.toList) := by
    rw [String.toList_append, hPfx]; rfl
  have hR : "```".toList = '`' :: ['`', '`'] := rfl
  exact ne_of_head_char_ne hL hR hNe

theorem renderCanonicalBody_no_close_fence (doc : CanonicalDoc) :
    "```" ∉ renderCanonicalBody doc := by
  unfold renderCanonicalBody
  intro hMem
  simp only [List.mem_append, List.mem_cons, List.not_mem_nil, or_false, List.mem_map] at hMem
  rcases hMem with (hHead | ⟨s, _, hSlot⟩) | ⟨c, _, hCol⟩
  · rcases hHead with h | h | h | h | h | h
    · exact prefix_ne_close_fence (pfx := "archetype: ") (c := 'a') (tl := "rchetype: ".toList) rfl (by decide) h.symm
    · exact prefix_ne_close_fence (pfx := "palette: ") (c := 'p') (tl := "alette: ".toList) rfl (by decide) h.symm
    · exact prefix_ne_close_fence (pfx := "font_pair: ") (c := 'f') (tl := "ont_pair: ".toList) rfl (by decide) h.symm
    · exact prefix_ne_close_fence (pfx := "density: ") (c := 'd') (tl := "ensity: ".toList) rfl (by decide) h.symm
    · exact prefix_ne_close_fence (pfx := "radius: ") (c := 'r') (tl := "adius: ".toList) rfl (by decide) h.symm
    · exact prefix_ne_close_fence (pfx := "forbid_network_egress: ") (c := 'f') (tl := "orbid_network_egress: ".toList) rfl (by decide) h.symm
  · exact prefix_ne_close_fence (pfx := "slot: ") (c := 's') (tl := "lot: ".toList) rfl (by decide) hSlot
  · exact prefix_ne_close_fence (pfx := "col: ") (c := 'c') (tl := "ol: ".toList) rfl (by decide) hCol

/-- Parse a `CANONICAL.md` file by extracting its fenced `swl-canonical` block
    and decoding every typed field, slot, and schema column. -/
def parseCanonicalMd (lines : List String) : Option CanonicalDoc :=
  match extractFenceBody lines with
  | some body => parseCanonicalBody body
  | none => none

/-- MC1a: Bijective `CANONICAL.md` round-trip — rendering any `CanonicalDoc` to
    Markdown lines and parsing it back yields the exact `CanonicalDoc` with zero drift. -/
theorem parseCanonicalMd_renderCanonicalMd (doc : CanonicalDoc) :
    parseCanonicalMd (renderCanonicalMd doc) = some doc := by
  unfold parseCanonicalMd renderCanonicalMd
  have hExtract :=
    extractFenceBody_append ["# CANONICAL.md"] (renderCanonicalBody doc) []
      (by decide) (renderCanonicalBody_no_close_fence doc)
  have hShape :
      ["# CANONICAL.md", "```swl-canonical"] ++ renderCanonicalBody doc ++ ["```"] =
      ["# CANONICAL.md"] ++ "```swl-canonical" :: (renderCanonicalBody doc ++ "```" :: []) := by
    simp
  rw [hShape, hExtract]
  exact parseCanonicalBody_render doc

/-- MC1b: Surrounding human-authored prose before and after the fenced
    `swl-canonical` block NEVER alters the parsed `CanonicalDoc`. -/
theorem parseCanonicalMd_ignores_surrounding_prose
    (doc : CanonicalDoc) (proseBefore proseAfter : List String)
    (hNoOpen : "```swl-canonical" ∉ proseBefore) :
    parseCanonicalMd (proseBefore ++ renderCanonicalMd doc ++ proseAfter) = some doc := by
  unfold parseCanonicalMd renderCanonicalMd
  have hNoOpenAll : "```swl-canonical" ∉ (proseBefore ++ ["# CANONICAL.md"]) := by
    intro hMem
    rcases List.mem_append.mp hMem with h1 | h2
    · exact hNoOpen h1
    · simp at h2
  have hExtract :=
    extractFenceBody_append (proseBefore ++ ["# CANONICAL.md"])
      (renderCanonicalBody doc) proseAfter
      hNoOpenAll (renderCanonicalBody_no_close_fence doc)
  have hShape :
      proseBefore ++ (["# CANONICAL.md", "```swl-canonical"] ++ renderCanonicalBody doc ++ ["```"]) ++ proseAfter =
      (proseBefore ++ ["# CANONICAL.md"]) ++
        "```swl-canonical" :: (renderCanonicalBody doc ++ "```" :: proseAfter) := by
    simp [List.append_assoc]
  rw [hShape, hExtract]
  exact parseCanonicalBody_render doc

/-- MC1c: `renderCanonicalMd` is strictly injective (distinct `CanonicalDoc` values
    always produce distinct `CANONICAL.md` line sequences). -/
theorem renderCanonicalMd_injective (d1 d2 : CanonicalDoc)
    (h : renderCanonicalMd d1 = renderCanonicalMd d2) : d1 = d2 := by
  have h1 := parseCanonicalMd_renderCanonicalMd d1
  have h2 := parseCanonicalMd_renderCanonicalMd d2
  rw [h] at h1
  rw [h1] at h2
  exact Option.some.inj h2

/-- Semantic sculpt edits coming from voice commands, 1-click suggestion chips,
    or live palette/typography tuners. -/
inductive CanonicalSculptEdit where
  | setPalette (p : PaletteId)
  | setFont (f : FontGenomeId)
  | setDensity (d : DensityId)
  | setRadius (r : RadiusId)
  | appendSlot (s : SlotId)
  | appendColumn (c : SchemaColumn)
  deriving DecidableEq, Repr

def applyCanonicalEdit (doc : CanonicalDoc) : CanonicalSculptEdit → CanonicalDoc
  | .setPalette p   => { doc with palette := p }
  | .setFont f      => { doc with fontPair := f }
  | .setDensity d   => { doc with density := d }
  | .setRadius r    => { doc with radius := r }
  | .appendSlot s   => { doc with slots := doc.slots ++ [s] }
  | .appendColumn c => { doc with schemaColumns := doc.schemaColumns ++ [c] }

/-- MC1d: Voice sculpting / 1-click suggestion edits followed by `CANONICAL.md`
    render + parse always recover the exact sculpted `CanonicalDoc` (zero drift). -/
theorem canonical_sculpt_roundtrip_zero_drift (doc : CanonicalDoc) (edit : CanonicalSculptEdit) :
    parseCanonicalMd (renderCanonicalMd (applyCanonicalEdit doc edit)) =
      some (applyCanonicalEdit doc edit) :=
  parseCanonicalMd_renderCanonicalMd (applyCanonicalEdit doc edit)

/-! ## MC2 — Trusted vs. Untrusted Fence Non-Contamination (`CONTEXT.md`) -/

/-- Information-flow taint lattice for `CONTEXT.md` blocks. -/
inductive TaintLevel where
  | trusted
  | untrusted
  deriving DecidableEq, Repr

def TaintLevel.name : TaintLevel → String
  | .trusted   => "trusted"
  | .untrusted => "untrusted"

/-- Monotonic join on `TaintLevel`: any untrusted input taints the result. -/
def mergeTaint : TaintLevel → TaintLevel → TaintLevel
  | .trusted, .trusted => .trusted
  | _, _               => .untrusted

/-- MC2a: Untrusted taint strictly absorbs on both sides (`mergeTaint .untrusted _ = .untrusted`). -/
theorem mergeTaint_untrusted_absorbs (t : TaintLevel) :
    mergeTaint .untrusted t = .untrusted ∧ mergeTaint t .untrusted = .untrusted := by
  cases t <;> simp [mergeTaint]

theorem mergeTaint_comm (a b : TaintLevel) : mergeTaint a b = mergeTaint b a := by
  cases a <;> cases b <;> rfl

theorem mergeTaint_assoc (a b c : TaintLevel) :
    mergeTaint (mergeTaint a b) c = mergeTaint a (mergeTaint b c) := by
  cases a <;> cases b <;> cases c <;> rfl

theorem mergeTaint_idem (t : TaintLevel) : mergeTaint t t = t := by
  cases t <;> rfl

/-- Typed fenced blocks inside `CONTEXT.md` carrying their measured token budget. -/
inductive ContextMdBlock where
  | trustedUserRule        (ruleId : Nat) (priority : Nat) (tokens : Nat)
  | trustedDomainFact      (factId : Nat) (priority : Nat) (tokens : Nat)
  | untrustedVisionOcr     (scanId : Nat) (confidencePct : Nat) (tokens : Nat)
  | untrustedExternalQuote (sourceId : Nat) (tokens : Nat)
  | recordRefUlid          (ulidRank : Nat) (tokens : Nat)
  deriving DecidableEq, Repr

/-- Taint classification assigned by the `CONTEXT.md` fence parser. -/
def blockTaint : ContextMdBlock → TaintLevel
  | .trustedUserRule _ _ _      => .trusted
  | .trustedDomainFact _ _ _    => .trusted
  | .untrustedVisionOcr _ _ _   => .untrusted
  | .untrustedExternalQuote _ _ => .untrusted
  | .recordRefUlid _ _          => .trusted

/-- Combined taint of an entire block sequence via left-to-right `mergeTaint`. -/
def combinedTaint : List ContextMdBlock → TaintLevel
  | [] => .trusted
  | b :: rest => mergeTaint (blockTaint b) (combinedTaint rest)

theorem combinedTaint_untrusted_of_mem (blocks : List ContextMdBlock) (b : ContextMdBlock)
    (hMem : b ∈ blocks) (hUntrusted : blockTaint b = .untrusted) :
    combinedTaint blocks = .untrusted := by
  induction blocks with
  | nil => cases hMem
  | cons x rest ih =>
    simp only [combinedTaint]
    rcases List.mem_cons.mp hMem with rfl | hTail
    · rw [hUntrusted]; exact (mergeTaint_untrusted_absorbs _).1
    · rw [ih hTail]; exact (mergeTaint_untrusted_absorbs _).2

/-- Executable rule predicate: ONLY user-authored trusted rules and trusted domain
    facts may guide model execution; OCR dumps, external quotes, and ULID data
    pointers are never executable rules. -/
def isExecutableRule : ContextMdBlock → Bool
  | .trustedUserRule _ _ _      => true
  | .trustedDomainFact _ _ _    => true
  | .untrustedVisionOcr _ _ _   => false
  | .untrustedExternalQuote _ _ => false
  | .recordRefUlid _ _          => false

/-- Extract executable policy rules from `CONTEXT.md`. -/
def extractExecutableRules (blocks : List ContextMdBlock) : List ContextMdBlock :=
  blocks.filter isExecutableRule

/-- MC2b: Non-contamination — NO `untrustedVisionOcr` or `untrustedExternalQuote`
    block EVER appears in `extractExecutableRules`, and every extracted block
    carries `blockTaint = .trusted`. -/
theorem untrusted_fence_never_elevates_to_trusted
    (blocks : List ContextMdBlock) (b : ContextMdBlock)
    (hMem : b ∈ extractExecutableRules blocks) :
    blockTaint b = .trusted ∧
    (∀ scanId conf tok, b ≠ .untrustedVisionOcr scanId conf tok) ∧
    (∀ sourceId tok, b ≠ .untrustedExternalQuote sourceId tok) := by
  unfold extractExecutableRules at hMem
  have hExec : isExecutableRule b = true := (List.mem_filter.mp hMem).2
  cases b with
  | trustedUserRule _ _ _ =>
    exact ⟨rfl, (fun _ _ _ h => by cases h), (fun _ _ h => by cases h)⟩
  | trustedDomainFact _ _ _ =>
    exact ⟨rfl, (fun _ _ _ h => by cases h), (fun _ _ h => by cases h)⟩
  | untrustedVisionOcr _ _ _ => simp [isExecutableRule] at hExec
  | untrustedExternalQuote _ _ => simp [isExecutableRule] at hExec
  | recordRefUlid _ _ => simp [isExecutableRule] at hExec

theorem untrusted_vision_ocr_excluded (blocks : List ContextMdBlock)
    (scanId conf tok : Nat) :
    ContextMdBlock.untrustedVisionOcr scanId conf tok ∉ extractExecutableRules blocks := by
  intro hMem
  exact (untrusted_fence_never_elevates_to_trusted blocks _ hMem).2.1 scanId conf tok rfl

theorem untrusted_external_quote_excluded (blocks : List ContextMdBlock)
    (sourceId tok : Nat) :
    ContextMdBlock.untrustedExternalQuote sourceId tok ∉ extractExecutableRules blocks := by
  intro hMem
  exact (untrusted_fence_never_elevates_to_trusted blocks _ hMem).2.2 sourceId tok rfl

theorem extractExecutableRules_all_trusted (blocks : List ContextMdBlock) :
    combinedTaint (extractExecutableRules blocks) = .trusted := by
  induction blocks with
  | nil => rfl
  | cons b rest ih =>
    unfold extractExecutableRules at ih ⊢
    cases b with
    | trustedUserRule _ _ _ =>
      simp [List.filter_cons, isExecutableRule, combinedTaint, blockTaint, mergeTaint, ih]
    | trustedDomainFact _ _ _ =>
      simp [List.filter_cons, isExecutableRule, combinedTaint, blockTaint, mergeTaint, ih]
    | untrustedVisionOcr _ _ _ =>
      simp [isExecutableRule, ih]
    | untrustedExternalQuote _ _ =>
      simp [isExecutableRule, ih]
    | recordRefUlid _ _ =>
      simp [isExecutableRule, ih]

/-- MC2c: Prompt-injection non-interference — injecting ANY untrusted block
    (`untrustedVisionOcr` or `untrustedExternalQuote`) anywhere in `CONTEXT.md`
    leaves `extractExecutableRules` bit-for-bit identical. -/
theorem extractExecutableRules_invariant_under_untrusted_injection
    (before after : List ContextMdBlock) (inj : ContextMdBlock)
    (hUntrusted : blockTaint inj = .untrusted) :
    extractExecutableRules (before ++ inj :: after) =
      extractExecutableRules (before ++ after) := by
  have hFalse : isExecutableRule inj = false := by
    cases inj <;> simp [blockTaint, isExecutableRule] at hUntrusted ⊢
  simp [extractExecutableRules, List.filter_append, hFalse]

/-! ## MC3 — Canonical Structured Data Idempotence & Determinism -/

/-- SI physical units & ISO-4217 currency minor/major units supported by the
    Canonical Data Engine. -/
inductive CanonicalUnit where
  | milligram
  | gram
  | kilogram
  | ounce
  | pound
  | millimeter
  | centimeter
  | meter
  | kilometer
  | milliliter
  | liter
  | usdCents
  | usdDollars
  | eurCents
  | eurEuros
  | gbpPence
  | gbpPounds
  | jpyYen
  | count
  deriving DecidableEq, Repr

def CanonicalUnit.name : CanonicalUnit → String
  | .milligram  => "mg"
  | .gram       => "g"
  | .kilogram   => "kg"
  | .ounce      => "oz"
  | .pound      => "lb"
  | .millimeter => "mm"
  | .centimeter => "cm"
  | .meter      => "m"
  | .kilometer  => "km"
  | .milliliter => "ml"
  | .liter      => "l"
  | .usdCents   => "usd_cents"
  | .usdDollars => "usd_dollars"
  | .eurCents   => "eur_cents"
  | .eurEuros   => "eur_euros"
  | .gbpPence   => "gbp_pence"
  | .gbpPounds  => "gbp_pounds"
  | .jpyYen     => "jpy_yen"
  | .count      => "count"

/-- Canonical SI / ISO-4217 base unit projection. -/
def normalizeUnit : CanonicalUnit → CanonicalUnit
  | .milligram  | .gram       | .kilogram | .ounce | .pound => .milligram
  | .millimeter | .centimeter | .meter    | .kilometer      => .millimeter
  | .milliliter | .liter                                    => .milliliter
  | .usdCents   | .usdDollars                               => .usdCents
  | .eurCents   | .eurEuros                                 => .eurCents
  | .gbpPence   | .gbpPounds                                => .gbpPence
  | .jpyYen                                                 => .jpyYen
  | .count                                                  => .count

/-- Exact integer scaling factor from `u` to its canonical base unit
    (always `1` once normalized to a base unit). -/
def unitScaleToBase : CanonicalUnit → Nat
  | .milligram  => 1
  | .gram       => 1000
  | .kilogram   => 1000000
  | .ounce      => 28350
  | .pound      => 453592
  | .millimeter => 1
  | .centimeter => 10
  | .meter      => 1000
  | .kilometer  => 1000000
  | .milliliter => 1
  | .liter      => 1000
  | .usdCents   => 1
  | .usdDollars => 100
  | .eurCents   => 1
  | .eurEuros   => 100
  | .gbpPence   => 1
  | .gbpPounds  => 100
  | .jpyYen     => 1
  | .count      => 1

theorem normalizeUnit_idempotent (u : CanonicalUnit) :
    normalizeUnit (normalizeUnit u) = normalizeUnit u := by
  cases u <;> rfl

theorem unitScaleToBase_normalizeUnit (u : CanonicalUnit) :
    unitScaleToBase (normalizeUnit u) = 1 := by
  cases u <;> rfl

/-- Scale primary quantity field (field key `0`) into canonical base units. -/
def scaleQuantityField (scale : Nat) (fs : List (Nat × Nat)) : List (Nat × Nat) :=
  if scale == 1 then fs
  else fs.map (fun kv => if kv.1 == 0 then (0, kv.2 * scale) else kv)

theorem scaleQuantityField_one (fs : List (Nat × Nat)) :
    scaleQuantityField 1 fs = fs := rfl

/-- Strictly ascending key predicate on `(key, value)` field pairs:
    proves BOTH deterministic ascending key order AND zero duplicate keys. -/
def isStrictKeySorted : List (Nat × Nat) → Bool
  | [] => true
  | [_] => true
  | (k1, _) :: (k2, v2) :: rest => (k1 < k2) && isStrictKeySorted ((k2, v2) :: rest)

/-- Insert `(k, v)` into a strictly key-sorted list with deterministic
    last-write-wins key deduplication (existing tail entry wins on equal key). -/
def insertField (kv : Nat × Nat) : List (Nat × Nat) → List (Nat × Nat)
  | [] => [kv]
  | (k', v') :: rest =>
    if kv.1 < k' then kv :: (k', v') :: rest
    else if kv.1 == k' then (k', v') :: rest
    else (k', v') :: insertField kv rest

/-- Deterministic sort + key-deduplication over field pairs. -/
def sortDedupFields : List (Nat × Nat) → List (Nat × Nat)
  | [] => []
  | kv :: rest => insertField kv (sortDedupFields rest)

theorem insertField_nonempty (kv : Nat × Nat) (xs : List (Nat × Nat)) :
    insertField kv xs ≠ [] := by
  cases xs with
  | nil => simp [insertField]
  | cons hd tl =>
    simp only [insertField]
    split
    · simp
    · split <;> simp

theorem insertField_head_gt (k0 : Nat) (kv : Nat × Nat) (xs : List (Nat × Nat))
    (hKv : k0 < kv.1)
    (hXs : match xs with | [] => True | (k1, _) :: _ => k0 < k1) :
    match insertField kv xs with | [] => True | (kh, _) :: _ => k0 < kh := by
  cases xs with
  | nil => simpa [insertField] using hKv
  | cons p rest =>
    cases p with
    | mk k1 v1 =>
      simp only [insertField]
      by_cases h1 : kv.1 < k1
      · simp [h1, hKv]
      · by_cases h2 : (kv.1 == k1) = true
        · simp [h1, h2]; exact hXs
        · simp [h1, h2]; exact hXs

theorem insertField_strict_sorted (kv : Nat × Nat) (xs : List (Nat × Nat))
    (hSorted : isStrictKeySorted xs = true) :
    isStrictKeySorted (insertField kv xs) = true := by
  induction xs with
  | nil => rfl
  | cons p rest ih =>
    cases p with
    | mk k1 v1 =>
      simp only [insertField]
      split
      · rename_i hLt
        simp [isStrictKeySorted, hLt, hSorted]
      · split
        · exact hSorted
        · rename_i hNotLt hNotEq
          have hGt : k1 < kv.1 := by
            simp only [beq_iff_eq] at hNotEq
            omega
          cases rest with
          | nil =>
            simp [insertField, isStrictKeySorted, hGt]
          | cons p2 rest2 =>
            cases p2 with
            | mk k2 v2 =>
              simp only [isStrictKeySorted, Bool.and_eq_true, decide_eq_true_eq] at hSorted
              have hTail := ih hSorted.2
              have hHead := insertField_head_gt k1 kv ((k2, v2) :: rest2) hGt hSorted.1
              cases hIns : insertField kv ((k2, v2) :: rest2) with
              | nil => exact absurd hIns (insertField_nonempty kv _)
              | cons q qs =>
                cases q with
                | mk kq vq =>
                  rw [hIns] at hTail hHead
                  simp [isStrictKeySorted, hHead, hTail]

theorem sortDedupFields_strict_sorted (fs : List (Nat × Nat)) :
    isStrictKeySorted (sortDedupFields fs) = true := by
  induction fs with
  | nil => rfl
  | cons kv rest ih => exact insertField_strict_sorted kv (sortDedupFields rest) ih

theorem sortDedupFields_of_strict_sorted (fs : List (Nat × Nat))
    (hSorted : isStrictKeySorted fs = true) :
    sortDedupFields fs = fs := by
  induction fs with
  | nil => rfl
  | cons p rest ih =>
    cases p with
    | mk k1 v1 =>
      cases rest with
      | nil => rfl
      | cons p2 rest2 =>
        cases p2 with
        | mk k2 v2 =>
          simp only [isStrictKeySorted, Bool.and_eq_true, decide_eq_true_eq] at hSorted
          have hTail := ih hSorted.2
          change insertField (k1, v1) (sortDedupFields ((k2, v2) :: rest2)) =
            (k1, v1) :: (k2, v2) :: rest2
          rw [hTail]
          simp [insertField, hSorted.1]

theorem sortDedupFields_idempotent (fs : List (Nat × Nat)) :
    sortDedupFields (sortDedupFields fs) = sortDedupFields fs :=
  sortDedupFields_of_strict_sorted _ (sortDedupFields_strict_sorted fs)

/-- Canonical structured operational record stored in the encrypted local vault
    and mirrored as deterministic canonical JSON/Markdown rows. -/
structure CanonicalRecord where
  ulidRank : Nat
  timestampUtc : Nat
  unit : CanonicalUnit
  fields : List (Nat × Nat)
  deriving DecidableEq, Repr

/-- Normalize a single record: scale primary quantity field to canonical SI/ISO-4217
    base unit, project `unit` to canonical base, and sort + deduplicate `fields`. -/
def normalizeRecord (r : CanonicalRecord) : CanonicalRecord :=
  { ulidRank := r.ulidRank
    timestampUtc := r.timestampUtc
    unit := normalizeUnit r.unit
    fields := sortDedupFields (scaleQuantityField (unitScaleToBase r.unit) r.fields) }

/-- Predicate: record is already in canonical base unit with strictly sorted,
    deduplicated field keys. -/
def isRecordNormalized (r : CanonicalRecord) : Bool :=
  (r.unit == normalizeUnit r.unit) && isStrictKeySorted r.fields

theorem normalizeRecord_is_normalized (r : CanonicalRecord) :
    isRecordNormalized (normalizeRecord r) = true := by
  simp [isRecordNormalized, normalizeRecord, normalizeUnit_idempotent,
    sortDedupFields_strict_sorted]

/-- MC3a: Record normalization is strictly idempotent (`normalizeRecord (normalizeRecord r) = normalizeRecord r`). -/
theorem normalizeRecord_idempotent (r : CanonicalRecord) :
    normalizeRecord (normalizeRecord r) = normalizeRecord r := by
  unfold normalizeRecord
  dsimp only
  rw [normalizeUnit_idempotent, unitScaleToBase_normalizeUnit, scaleQuantityField_one,
    sortDedupFields_idempotent]

theorem normalizeRecord_of_normalized (r : CanonicalRecord)
    (hNorm : isRecordNormalized r = true) :
    normalizeRecord r = r := by
  cases r with
  | mk ulid ts u fs =>
    simp only [isRecordNormalized, Bool.and_eq_true, beq_iff_eq] at hNorm
    obtain ⟨hUnit, hFields⟩ := hNorm
    have hScale : unitScaleToBase u = 1 := by
      rw [hUnit]
      exact unitScaleToBase_normalizeUnit u
    simp only [normalizeRecord, ← hUnit, hScale, scaleQuantityField_one,
      sortDedupFields_of_strict_sorted fs hFields]

/-- Strictly ULID-ordered, ULID-deduplicated, per-record-normalized table predicate. -/
def isCanonicalSorted : List CanonicalRecord → Bool
  | [] => true
  | [r] => isRecordNormalized r
  | r1 :: r2 :: rest =>
    (r1.ulidRank < r2.ulidRank) &&
    isRecordNormalized r1 &&
    isCanonicalSorted (r2 :: rest)

/-- Insert a normalized record into a canonical table ordered by strictly ascending
    `ulidRank` with deterministic last-write-wins ULID deduplication. -/
def insertCanonicalRecord (r : CanonicalRecord) :
    List CanonicalRecord → List CanonicalRecord
  | [] => [r]
  | r' :: rest =>
    if r.ulidRank < r'.ulidRank then r :: r' :: rest
    else if r.ulidRank == r'.ulidRank then r' :: rest
    else r' :: insertCanonicalRecord r rest

/-- Canonicalize an arbitrary list of records into deterministic byte-stable order. -/
def canonicalizeTable : List CanonicalRecord → List CanonicalRecord
  | [] => []
  | r :: rest => insertCanonicalRecord (normalizeRecord r) (canonicalizeTable rest)

theorem insertCanonicalRecord_nonempty (r : CanonicalRecord) (rs : List CanonicalRecord) :
    insertCanonicalRecord r rs ≠ [] := by
  cases rs with
  | nil => simp [insertCanonicalRecord]
  | cons hd tl =>
    simp only [insertCanonicalRecord]
    split
    · simp
    · split <;> simp

theorem insertCanonicalRecord_head_gt (u0 : Nat) (r : CanonicalRecord)
    (rs : List CanonicalRecord)
    (hR : u0 < r.ulidRank)
    (hRs : match rs with | [] => True | r1 :: _ => u0 < r1.ulidRank) :
    match insertCanonicalRecord r rs with | [] => True | rh :: _ => u0 < rh.ulidRank := by
  cases rs with
  | nil => simpa [insertCanonicalRecord] using hR
  | cons r1 rest =>
    simp only [insertCanonicalRecord]
    by_cases h1 : r.ulidRank < r1.ulidRank
    · simp [h1, hR]
    · by_cases h2 : (r.ulidRank == r1.ulidRank) = true
      · simp [h1, h2]; exact hRs
      · simp [h1, h2]; exact hRs

theorem insertCanonicalRecord_sorted (r : CanonicalRecord) (rs : List CanonicalRecord)
    (hNorm : isRecordNormalized r = true)
    (hSorted : isCanonicalSorted rs = true) :
    isCanonicalSorted (insertCanonicalRecord r rs) = true := by
  induction rs with
  | nil => simp [insertCanonicalRecord, isCanonicalSorted, hNorm]
  | cons r1 rest ih =>
    simp only [insertCanonicalRecord]
    split
    · rename_i hLt
      simp [isCanonicalSorted, hLt, hNorm, hSorted]
    · split
      · exact hSorted
      · rename_i hNotLt hNotEq
        have hGt : r1.ulidRank < r.ulidRank := by
          simp only [beq_iff_eq] at hNotEq
          omega
        cases rest with
        | nil =>
          simp only [isCanonicalSorted] at hSorted
          simp [insertCanonicalRecord, isCanonicalSorted, hGt, hSorted, hNorm]
        | cons r2 rest2 =>
          simp only [isCanonicalSorted, Bool.and_eq_true, decide_eq_true_eq] at hSorted
          obtain ⟨⟨h12, hNorm1⟩, hTailSorted⟩ := hSorted
          have hTail := ih hTailSorted
          have hHead := insertCanonicalRecord_head_gt r1.ulidRank r (r2 :: rest2) hGt h12
          cases hIns : insertCanonicalRecord r (r2 :: rest2) with
          | nil => exact absurd hIns (insertCanonicalRecord_nonempty r _)
          | cons q qs =>
            rw [hIns] at hTail hHead
            simp [isCanonicalSorted, hHead, hNorm1, hTail]

/-- MC3b: `canonicalizeTable` always produces a strictly ULID-sorted,
    ULID-deduplicated, per-record-normalized table (`isCanonicalSorted = true`). -/
theorem canonical_records_sorted_dedup (rs : List CanonicalRecord) :
    isCanonicalSorted (canonicalizeTable rs) = true := by
  induction rs with
  | nil => rfl
  | cons r rest ih =>
    exact insertCanonicalRecord_sorted (normalizeRecord r) (canonicalizeTable rest)
      (normalizeRecord_is_normalized r) ih

theorem canonicalizeTable_of_sorted (rs : List CanonicalRecord)
    (hSorted : isCanonicalSorted rs = true) :
    canonicalizeTable rs = rs := by
  induction rs with
  | nil => rfl
  | cons r1 rest ih =>
    cases rest with
    | nil =>
      simp only [isCanonicalSorted] at hSorted
      simp [canonicalizeTable, insertCanonicalRecord, normalizeRecord_of_normalized r1 hSorted]
    | cons r2 rest2 =>
      simp only [isCanonicalSorted, Bool.and_eq_true, decide_eq_true_eq] at hSorted
      obtain ⟨⟨h12, hNorm1⟩, hTailSorted⟩ := hSorted
      have hTail := ih hTailSorted
      change insertCanonicalRecord (normalizeRecord r1) (canonicalizeTable (r2 :: rest2)) =
        r1 :: r2 :: rest2
      rw [hTail, normalizeRecord_of_normalized r1 hNorm1]
      simp [insertCanonicalRecord, h12]

/-- MC3c: Full table canonicalization is strictly idempotent. -/
theorem canonicalizeTable_idempotent (rs : List CanonicalRecord) :
    canonicalizeTable (canonicalizeTable rs) = canonicalizeTable rs :=
  canonicalizeTable_of_sorted _ (canonical_records_sorted_dedup rs)

/-! ## MC4 — Bounded Local-LLM Working Memory & Bubble-Safe Blueprint Export -/

/-- Measured token footprint of a single `CONTEXT.md` block. -/
def blockTokens : ContextMdBlock → Nat
  | .trustedUserRule _ _ tok      => tok
  | .trustedDomainFact _ _ tok    => tok
  | .untrustedVisionOcr _ _ tok   => tok
  | .untrustedExternalQuote _ tok => tok
  | .recordRefUlid _ tok          => tok

/-- Total measured tokens across a retrieval window. -/
def windowTokens : List ContextMdBlock → Nat
  | [] => 0
  | b :: rest => blockTokens b + windowTokens rest

/-- Greedy bounded knapsack packer: skips any block exceeding remaining budget
    and never exceeds `rem`. -/
def takeWithinBudget : Nat → List ContextMdBlock → List ContextMdBlock
  | _, [] => []
  | rem, b :: rest =>
    let cost := blockTokens b
    if cost ≤ rem then b :: takeWithinBudget (rem - cost) rest
    else takeWithinBudget rem rest

theorem takeWithinBudget_tokens_le (budget : Nat) (blocks : List ContextMdBlock) :
    windowTokens (takeWithinBudget budget blocks) ≤ budget := by
  induction blocks generalizing budget with
  | nil => simp [takeWithinBudget, windowTokens]
  | cons b rest ih =>
    simp only [takeWithinBudget]
    split
    · rename_i hLe
      have hRest := ih (budget - blockTokens b)
      simp only [windowTokens]
      omega
    · exact ih budget

theorem takeWithinBudget_mem_sub (budget : Nat) (blocks : List ContextMdBlock)
    (b : ContextMdBlock) (hMem : b ∈ takeWithinBudget budget blocks) :
    b ∈ blocks := by
  induction blocks generalizing budget with
  | nil => simp [takeWithinBudget] at hMem
  | cons x rest ih =>
    simp only [takeWithinBudget] at hMem
    split at hMem
    · rcases List.mem_cons.mp hMem with rfl | hTail
      · exact List.mem_cons_self ..
      · exact List.mem_cons_of_mem x (ih (budget - blockTokens x) hTail)
    · exact List.mem_cons_of_mem x (ih budget hMem)

/-- Deterministic retrieval ordering: trusted executable rules & facts first,
    then trusted ULID record references, then untrusted OCR/quote excerpts last. -/
def prioritizeBlocks (blocks : List ContextMdBlock) : List ContextMdBlock :=
  blocks.filter isExecutableRule ++
  blocks.filter (fun b => !isExecutableRule b && blockTaint b == .trusted) ++
  blocks.filter (fun b => blockTaint b == .untrusted)

/-- Project `CONTEXT.md` blocks into a bounded local-LLM working-memory window. -/
def projectRetrievalWindow (maxTokens : Nat) (blocks : List ContextMdBlock) :
    List ContextMdBlock :=
  takeWithinBudget maxTokens (prioritizeBlocks blocks)

/-- Project ONLY trusted executable `CONTEXT.md` rules into a bounded window
    for constrained tool-calling prompts. -/
def projectTrustedRetrievalWindow (maxTokens : Nat) (blocks : List ContextMdBlock) :
    List ContextMdBlock :=
  takeWithinBudget maxTokens (extractExecutableRules blocks)

/-- MC4a: General retrieval window token budget theorem (`∀ maxTokens blocks`). -/
theorem context_window_within_budget (maxTokens : Nat) (blocks : List ContextMdBlock) :
    windowTokens (projectRetrievalWindow maxTokens blocks) ≤ maxTokens :=
  takeWithinBudget_tokens_le maxTokens (prioritizeBlocks blocks)

/-- MC4b: 1500-token local-LLM working-memory ceiling. -/
theorem context_window_within_1500 (blocks : List ContextMdBlock) :
    windowTokens (projectRetrievalWindow 1500 blocks) ≤ 1500 :=
  context_window_within_budget 1500 blocks

/-- MC4c: LFM3 600-token needle-in-a-haystack sweet-spot ceiling. -/
theorem context_window_within_lfm3_600 (blocks : List ContextMdBlock) :
    windowTokens (projectRetrievalWindow 600 blocks) ≤ 600 :=
  context_window_within_budget 600 blocks

theorem combinedTaint_trusted_of_all_trusted (blocks : List ContextMdBlock)
    (hAll : ∀ b ∈ blocks, blockTaint b = .trusted) :
    combinedTaint blocks = .trusted := by
  induction blocks with
  | nil => rfl
  | cons b rest ih =>
    have hb : blockTaint b = .trusted := hAll b (List.mem_cons_self ..)
    have hRest : combinedTaint rest = .trusted :=
      ih (fun x hx => hAll x (List.mem_cons_of_mem b hx))
    simp [combinedTaint, hb, hRest, mergeTaint]

/-- MC4d: Trusted retrieval window simultaneously stays within `maxTokens` AND
    has `combinedTaint = .trusted` (zero prompt-injection surface). -/
theorem trusted_retrieval_window_within_budget_and_clean
    (maxTokens : Nat) (blocks : List ContextMdBlock) :
    windowTokens (projectTrustedRetrievalWindow maxTokens blocks) ≤ maxTokens ∧
    combinedTaint (projectTrustedRetrievalWindow maxTokens blocks) = .trusted := by
  refine ⟨takeWithinBudget_tokens_le maxTokens (extractExecutableRules blocks), ?_⟩
  apply combinedTaint_trusted_of_all_trusted
  intro b hMem
  have hExec := takeWithinBudget_mem_sub maxTokens (extractExecutableRules blocks) b hMem
  exact (untrusted_fence_never_elevates_to_trusted blocks b hExec).1

/-! ### Bubble-Safe Blueprint Export (`SovereignWorkspace`) -/

/-- Single intent directive in `INTENT.md`, tagged by DLP PII scanner. -/
structure IntentLine where
  lineId : Nat
  containsPii : Bool
  deriving DecidableEq, Repr

/-- Revision entry in `EVOLUTION_LOG.md`. -/
structure EvolutionEntry where
  rev : Nat
  fromHash : Nat
  toHash : Nat
  deriving DecidableEq, Repr

/-- Complete 4-file Sovereign Markdown Workspace (`INTENT.md`, `CANONICAL.md`,
    `CONTEXT.md`, `EVOLUTION_LOG.md`) plus encrypted operational records,
    safe demo seed rows, and DLP status. -/
structure SovereignWorkspace where
  intentMd : List IntentLine
  canonicalMd : CanonicalDoc
  contextMd : List ContextMdBlock
  evolutionLogMd : List EvolutionEntry
  recordsEnc : List CanonicalRecord
  demoSeed : List CanonicalRecord
  dlpClean : Bool
  deriving DecidableEq, Repr

/-- Strip every PII-flagged line from `INTENT.md`. -/
def sanitizeIntentMd (lines : List IntentLine) : List IntentLine :=
  lines.filter (fun l => !l.containsPii)

theorem sanitizeIntentMd_no_pii (lines : List IntentLine) (line : IntentLine)
    (hMem : line ∈ sanitizeIntentMd lines) : line.containsPii = false := by
  unfold sanitizeIntentMd at hMem
  have h := (List.mem_filter.mp hMem).2
  cases hb : line.containsPii
  · rfl
  · simp [hb] at h

theorem sanitizeIntentMd_idempotent (lines : List IntentLine) :
    sanitizeIntentMd (sanitizeIntentMd lines) = sanitizeIntentMd lines := by
  induction lines with
  | nil => rfl
  | cons l rest ih =>
    unfold sanitizeIntentMd at ih ⊢
    cases hb : l.containsPii <;> simp [hb, ih]

/-- Bubble-safe blueprint projector: ALWAYS strips `contextMd` personal notes,
    `recordsEnc` private operational rows, `evolutionLogMd` private history,
    and PII-tagged `intentMd` lines, keeping ONLY sanitized `intentMd` +
    zero-egress `canonicalMd` + canonicalized safe demo seed. -/
def exportShareableBlueprint (ws : SovereignWorkspace) : SovereignWorkspace :=
  { intentMd := sanitizeIntentMd ws.intentMd
    canonicalMd := { ws.canonicalMd with forbidNetworkEgress := true }
    contextMd := []
    evolutionLogMd := []
    recordsEnc := []
    demoSeed := canonicalizeTable ws.demoSeed
    dlpClean := true }

/-- Explicit Private Singularity Bubble airlock export gate: requires explicit
    user consent AND pre-export DLP clean status before emitting the stripped
    shareable blueprint. -/
def tryAirlockBlueprintExport (ws : SovereignWorkspace) (explicitUserConsent : Bool) :
    Option SovereignWorkspace :=
  if explicitUserConsent && ws.dlpClean then
    some (exportShareableBlueprint ws)
  else
    none

/-- MC4e: `exportShareableBlueprint` ALWAYS strips `contextMd` personal notes,
    `recordsEnc` private operational rows, `evolutionLogMd`, and PII `intentMd`
    lines, enforces `forbidNetworkEgress = true` and `dlpClean = true`, and
    canonicalizes the safe demo seed. -/
theorem export_blueprint_strips_private_context (ws : SovereignWorkspace) :
    let exported := exportShareableBlueprint ws
    exported.contextMd = [] ∧
    exported.recordsEnc = [] ∧
    exported.evolutionLogMd = [] ∧
    exported.canonicalMd.forbidNetworkEgress = true ∧
    exported.dlpClean = true ∧
    (∀ line ∈ exported.intentMd, line.containsPii = false) ∧
    isCanonicalSorted exported.demoSeed = true := by
  dsimp only [exportShareableBlueprint]
  refine ⟨rfl, rfl, rfl, rfl, rfl, ?_, canonical_records_sorted_dedup ws.demoSeed⟩
  intro line hMem
  exact sanitizeIntentMd_no_pii ws.intentMd line hMem

/-- MC4f: The exported blueprint's `CANONICAL.md` remains bijectively round-trippable. -/
theorem export_blueprint_preserves_canonical_roundtrip (ws : SovereignWorkspace) :
    parseCanonicalMd (renderCanonicalMd (exportShareableBlueprint ws).canonicalMd) =
      some (exportShareableBlueprint ws).canonicalMd :=
  parseCanonicalMd_renderCanonicalMd (exportShareableBlueprint ws).canonicalMd

/-- MC4g: Blueprint export is strictly idempotent. -/
theorem export_blueprint_idempotent (ws : SovereignWorkspace) :
    exportShareableBlueprint (exportShareableBlueprint ws) = exportShareableBlueprint ws := by
  cases ws with
  | mk intent can ctx evo recs seed dlp =>
    simp [exportShareableBlueprint, sanitizeIntentMd_idempotent, canonicalizeTable_idempotent]

/-- MC4h: Airlock blueprint export succeeds ONLY with explicit user consent AND
    `dlpClean = true`, and every emitted blueprint has empty `contextMd` and
    empty `recordsEnc`. -/
theorem tryAirlockBlueprintExport_requires_consent_and_dlp
    (ws : SovereignWorkspace) (consent : Bool) (exported : SovereignWorkspace)
    (hSome : tryAirlockBlueprintExport ws consent = some exported) :
    consent = true ∧ ws.dlpClean = true ∧
    exported.contextMd = [] ∧ exported.recordsEnc = [] := by
  unfold tryAirlockBlueprintExport at hSome
  cases hC : consent <;> cases hD : ws.dlpClean <;> simp [hC, hD] at hSome
  subst hSome
  exact ⟨rfl, rfl, rfl, rfl⟩

/-! ## `#eval` JSON Conformance Table Export (`markdown_canonical_context_table.json`) -/

def q (s : String) : String := "\"" ++ s ++ "\""
def row (cells : List String) : String := "[" ++ ",".intercalate (cells.map q) ++ "]"

def sampleDocFinance : CanonicalDoc :=
  { archetypeTag := { family := .financeLedgerPq, variant := ⟨2, by omega⟩ }
    palette := .swissFinance
    fontPair := .swissFinance
    density := .compact
    radius := .sharp
    forbidNetworkEgress := true
    slots := [.heroKpi, .primaryChart, .quickAdd, .mainList]
    schemaColumns :=
      [ { key := .ulid, colType := .text }
      , { key := .timestamp, colType := .isoTimestamp }
      , { key := .amount, colType := .int }
      , { key := .currency, colType := .isoCurrency }
      , { key := .category, colType := .text } ] }

def sampleDocTimeline : CanonicalDoc :=
  { archetypeTag := { family := .productivityTime, variant := ⟨0, by omega⟩ }
    palette := .calmTimeline
    fontPair := .softRounded
    density := .cozy
    radius := .pillSoft
    forbidNetworkEgress := true
    slots := [.heroKpi, .filterBar, .mainList, .bottomCta]
    schemaColumns :=
      [ { key := .ulid, colType := .text }
      , { key := .title, colType := .text }
      , { key := .status, colType := .boolFlag } ] }

def sampleDocHealth : CanonicalDoc :=
  { archetypeTag := { family := .healthFitnessBio, variant := ⟨5, by omega⟩ }
    palette := .midnightEmerald
    fontPair := .highLegibility
    density := .relaxedA11y
    radius := .soft
    forbidNetworkEgress := true
    slots := [.heroKpi, .primaryChart, .deviceHud]
    schemaColumns :=
      [ { key := .timestamp, colType := .isoTimestamp }
      , { key := .quantity, colType := .decimal }
      , { key := .unit, colType := .siUnit } ] }

def sampleDocIot : CanonicalDoc :=
  { archetypeTag := { family := .iotHardwareDev, variant := ⟨9, by omega⟩ }
    palette := .oledFocus
    fontPair := .terminalMono
    density := .compact
    radius := .sharp
    forbidNetworkEgress := true
    slots := [.deviceHud, .mainList]
    schemaColumns :=
      [ { key := .ulid, colType := .text }
      , { key := .notes, colType := .text } ] }

def sampleDocMinimal : CanonicalDoc :=
  { archetypeTag := { family := .journalCalmComms, variant := ⟨1, by omega⟩ }
    palette := .warmPaper
    fontPair := .editorialSerif
    density := .cozy
    radius := .soft
    forbidNetworkEgress := true
    slots := []
    schemaColumns := [] }

def sampleDocSculpted : CanonicalDoc :=
  applyCanonicalEdit
    (applyCanonicalEdit sampleDocTimeline (.setPalette .solarAmber))
    (.appendSlot .deviceHud)

def canonicalMdCases : List (String × CanonicalDoc × List String × List String) := [
  ("finance_ledger_full", sampleDocFinance, [], []),
  ("productivity_timeline", sampleDocTimeline, [], []),
  ("health_si_metrics", sampleDocHealth, [], []),
  ("iot_hardware_hud", sampleDocIot, [], []),
  ("minimal_empty_lists", sampleDocMinimal, [], []),
  ("sculpted_with_human_prose", sampleDocSculpted,
    ["User notes: do not cloud sync.", "Edited offline in sovereign vault."],
    ["## Trailing Human Memo", "Approved via voice chip."])
]

def canonicalMdRows : List String :=
  canonicalMdCases.map fun (cid, doc, beforeProse, afterProse) =>
    let md := renderCanonicalMd doc
    let rtOk := decide (parseCanonicalMd md = some doc)
    let proseOk := decide (parseCanonicalMd (beforeProse ++ md ++ afterProse) = some doc)
    row [ "canonical_md_roundtrip"
        , cid
        , "arch=" ++ doc.archetypeTag.wire ++ "|slots=" ++ toString doc.slots.length ++
          "|cols=" ++ toString doc.schemaColumns.length
        , "roundtrip=" ++ toString rtOk ++ "|prose_invariant=" ++ toString proseOk ++
          "|lines=" ++ toString md.length ++
          "|egress_forbidden=" ++ toString doc.forbidNetworkEgress ]

def taintCases : List (String × List ContextMdBlock) := [
  ("pure_trusted_rules_and_facts",
    [ .trustedUserRule 1 10 80
    , .trustedDomainFact 2 5 60 ]),
  ("injected_vision_ocr_prompt",
    [ .trustedUserRule 1 10 90
    , .untrustedVisionOcr 99 88 220
    , .trustedDomainFact 2 5 70 ]),
  ("injected_external_quote",
    [ .untrustedExternalQuote 404 180
    , .trustedUserRule 3 9 75 ]),
  ("mixed_rules_refs_ocr_quotes",
    [ .trustedUserRule 1 10 100
    , .recordRefUlid 7001 40
    , .untrustedVisionOcr 11 95 250
    , .trustedDomainFact 4 8 85
    , .untrustedExternalQuote 12 310 ]),
  ("all_untrusted_blocks_zero_exec",
    [ .untrustedVisionOcr 1 72 150
    , .untrustedExternalQuote 2 140 ]),
  ("ulid_refs_only_non_executable",
    [ .recordRefUlid 100 32
    , .recordRefUlid 101 32 ])
]

def hasUntrustedBlock (bs : List ContextMdBlock) : Bool :=
  bs.any (fun b => blockTaint b == .untrusted)

def taintRows : List String :=
  taintCases.map fun (cid, blocks) =>
    let exec := extractExecutableRules blocks
    let execTaint := combinedTaint exec
    let inTaint := combinedTaint blocks
    let untrustedExcluded := !hasUntrustedBlock exec
    let mergeAbsorb := decide (mergeTaint .untrusted .trusted = .untrusted)
    row [ "taint_fence_isolation"
        , cid
        , "blocks=" ++ toString blocks.length ++ "|input_taint=" ++ inTaint.name
        , "exec_count=" ++ toString exec.length ++
          "|exec_taint=" ++ execTaint.name ++
          "|untrusted_excluded=" ++ toString untrustedExcluded ++
          "|merge_absorbs=" ++ toString mergeAbsorb ]

def normDataCases : List (String × List CanonicalRecord) := [
  ("usd_dollars_to_cents_dedup",
    [ { ulidRank := 1001, timestampUtc := 1734000000, unit := .usdDollars,
        fields := [(3, 9), (0, 25), (1, 4), (0, 30)] } ]),
  ("kilograms_to_milligrams",
    [ { ulidRank := 2001, timestampUtc := 1734000100, unit := .kilogram,
        fields := [(2, 7), (0, 3), (2, 8)] } ]),
  ("meters_to_millimeters",
    [ { ulidRank := 3001, timestampUtc := 1734000200, unit := .meter,
        fields := [(5, 1), (0, 12)] } ]),
  ("liters_to_milliliters",
    [ { ulidRank := 4001, timestampUtc := 1734000300, unit := .liter,
        fields := [(0, 2), (1, 100)] } ]),
  ("unsorted_table_with_dup_ulids",
    [ { ulidRank := 5030, timestampUtc := 1734000500, unit := .eurEuros,
        fields := [(0, 10), (2, 1)] }
    , { ulidRank := 5010, timestampUtc := 1734000400, unit := .gram,
        fields := [(0, 50), (1, 2)] }
    , { ulidRank := 5030, timestampUtc := 1734000501, unit := .eurCents,
        fields := [(0, 1250), (2, 3)] }
    , { ulidRank := 5020, timestampUtc := 1734000450, unit := .gbpPounds,
        fields := [(0, 7)] } ]),
  ("already_canonical_fixed_point",
    [ { ulidRank := 6001, timestampUtc := 1734000600, unit := .usdCents,
        fields := [(0, 1999), (1, 42)] }
    , { ulidRank := 6002, timestampUtc := 1734000601, unit := .milligram,
        fields := [(0, 5000), (2, 1)] } ])
]

def normDataRows : List String :=
  normDataCases.map fun (cid, rs) =>
    let canon := canonicalizeTable rs
    let sortedOk := isCanonicalSorted canon
    let tableIdem := decide (canonicalizeTable canon = canon)
    let allRecIdem := rs.all (fun r => decide (normalizeRecord (normalizeRecord r) = normalizeRecord r))
    let firstUnit := match canon with | r :: _ => r.unit.name | [] => "none"
    let firstFields := match canon with | r :: _ => r.fields.length | [] => 0
    row [ "canonical_data_norm"
        , cid
        , "in_rows=" ++ toString rs.length
        , "out_rows=" ++ toString canon.length ++
          "|first_unit=" ++ firstUnit ++
          "|first_fields=" ++ toString firstFields ++
          "|sorted_dedup=" ++ toString sortedOk ++
          "|rec_idem=" ++ toString allRecIdem ++
          "|table_idem=" ++ toString tableIdem ]

def retrievalCases : List (String × Nat × Bool × List ContextMdBlock) := [
  ("lfm3_600_exact_fit", 600, false,
    [ .trustedUserRule 1 10 200
    , .trustedDomainFact 2 9 250
    , .recordRefUlid 100 150 ]),
  ("lfm3_600_overflow_prioritizes_trusted", 600, false,
    [ .untrustedVisionOcr 1 90 500
    , .trustedUserRule 1 10 240
    , .untrustedExternalQuote 2 450
    , .trustedDomainFact 2 8 220
    , .recordRefUlid 200 110
    , .trustedUserRule 3 7 180 ]),
  ("local_cap_1500_mixed_context", 1500, false,
    [ .trustedUserRule 1 10 350
    , .trustedDomainFact 2 8 300
    , .recordRefUlid 301 200
    , .untrustedVisionOcr 5 85 450
    , .untrustedExternalQuote 6 400
    , .recordRefUlid 302 180 ]),
  ("oversized_block_skipped_cleanly", 600, false,
    [ .trustedUserRule 1 10 900
    , .trustedDomainFact 2 9 320
    , .recordRefUlid 401 180 ]),
  ("trusted_only_600_window", 600, true,
    [ .untrustedVisionOcr 9 99 100
    , .trustedUserRule 1 10 280
    , .untrustedExternalQuote 10 100
    , .trustedDomainFact 2 8 270
    , .trustedUserRule 3 5 120 ]),
  ("empty_context_window", 1500, false, [])
]

def retrievalRows : List String :=
  retrievalCases.map fun (cid, budget, trustedOnly, blocks) =>
    let win :=
      if trustedOnly then projectTrustedRetrievalWindow budget blocks
      else projectRetrievalWindow budget blocks
    let used := windowTokens win
    let withinOk := decide (used ≤ budget)
    let winTaint := combinedTaint win
    row [ "retrieval_window"
        , cid
        , "budget=" ++ toString budget ++ "|in_blocks=" ++ toString blocks.length ++
          "|trusted_only=" ++ toString trustedOnly
        , "used=" ++ toString used ++
          "|selected=" ++ toString win.length ++
          "|within_budget=" ++ toString withinOk ++
          "|taint=" ++ winTaint.name ]

def samplePrivateWorkspace : SovereignWorkspace :=
  { intentMd :=
      [ { lineId := 1, containsPii := false }
      , { lineId := 2, containsPii := true }
      , { lineId := 3, containsPii := false } ]
    canonicalMd := sampleDocFinance
    contextMd :=
      [ .trustedUserRule 1 10 120
      , .untrustedVisionOcr 77 91 340
      , .recordRefUlid 9001 40 ]
    evolutionLogMd :=
      [ { rev := 1, fromHash := 111, toHash := 222 }
      , { rev := 2, fromHash := 222, toHash := 333 } ]
    recordsEnc :=
      [ { ulidRank := 9001, timestampUtc := 1734001000, unit := .usdDollars,
          fields := [(0, 4200), (1, 9)] } ]
    demoSeed :=
      [ { ulidRank := 20, timestampUtc := 1700000020, unit := .usdDollars,
          fields := [(1, 2), (0, 15)] }
      , { ulidRank := 10, timestampUtc := 1700000010, unit := .usdDollars,
          fields := [(0, 5), (0, 8)] } ]
    dlpClean := true }

def sampleDirtyDlpWorkspace : SovereignWorkspace :=
  { samplePrivateWorkspace with dlpClean := false }

def sampleEgressFlagWorkspace : SovereignWorkspace :=
  { samplePrivateWorkspace with
    canonicalMd := { sampleDocTimeline with forbidNetworkEgress := false } }

def blueprintCases : List (String × SovereignWorkspace × Bool) := [
  ("full_personal_ws_direct_export", samplePrivateWorkspace, true),
  ("airlock_denied_no_consent", samplePrivateWorkspace, false),
  ("airlock_denied_dlp_dirty", sampleDirtyDlpWorkspace, true),
  ("airlock_allowed_consent_and_clean", samplePrivateWorkspace, true),
  ("coerces_zero_egress_on_export", sampleEgressFlagWorkspace, true),
  ("export_idempotent_second_pass", exportShareableBlueprint samplePrivateWorkspace, true)
]

def blueprintRows : List String :=
  blueprintCases.map fun (cid, ws, consent) =>
    let exp := exportShareableBlueprint ws
    let gate := tryAirlockBlueprintExport ws consent
    let allowed := gate.isSome
    let ctxEmpty := exp.contextMd.isEmpty
    let recEmpty := exp.recordsEnc.isEmpty
    let evoEmpty := exp.evolutionLogMd.isEmpty
    let piiFree := exp.intentMd.all (fun l => !l.containsPii)
    let demoSorted := isCanonicalSorted exp.demoSeed
    let rtOk := decide (parseCanonicalMd (renderCanonicalMd exp.canonicalMd) = some exp.canonicalMd)
    let idemOk := decide (exportShareableBlueprint exp = exp)
    row [ "blueprint_export"
        , cid
        , "consent=" ++ toString consent ++ "|ws_dlp=" ++ toString ws.dlpClean ++
          "|in_ctx=" ++ toString ws.contextMd.length ++
          "|in_rec=" ++ toString ws.recordsEnc.length
        , "airlock_allowed=" ++ toString allowed ++
          "|ctx_empty=" ++ toString ctxEmpty ++
          "|rec_empty=" ++ toString recEmpty ++
          "|evo_empty=" ++ toString evoEmpty ++
          "|pii_free=" ++ toString piiFree ++
          "|demo_sorted=" ++ toString demoSorted ++
          "|egress_forbidden=" ++ toString exp.canonicalMd.forbidNetworkEgress ++
          "|rt=" ++ toString rtOk ++
          "|idem=" ++ toString idemOk ]

def exportTable : String :=
  "[" ++
    ",".intercalate
      (canonicalMdRows ++ taintRows ++ normDataRows ++ retrievalRows ++ blueprintRows) ++
  "]"

end MarkdownCanonicalContext

#eval MarkdownCanonicalContext.exportTable
