-- =========================================================================
-- 1. MASTER DICTIONARIES
-- =========================================================================
-- Shared catalogs, one row per name: every project points to them and keeps only its own
-- prices, codes and quantities. Their unique indexes live in unique.surql.
DEFINE TABLE IF NOT EXISTS unit SCHEMAFULL;
-- Always trimmed and lower case, whoever writes it: "HM" and "hm" are one unit. Lookups compare
-- `string::lowercase(string::trim(...))` against it (catalog.surql merges older duplicates).
DEFINE FIELD OVERWRITE name ON unit TYPE string VALUE string::lowercase(string::trim($value));

DEFINE TABLE IF NOT EXISTS input_type SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS name ON input_type TYPE string;
-- Display order of the fixed types seeded by schema/catalog.surql.
DEFINE FIELD IF NOT EXISTS position ON input_type TYPE int;

-- Catalog of partidas: one per name (whatever its case) and unit, shared by every project.
DEFINE TABLE IF NOT EXISTS item SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS name ON item TYPE string;
DEFINE FIELD OVERWRITE unit ON item TYPE option<record<unit>>;
DEFINE FIELD IF NOT EXISTS key ON item VALUE string::lowercase(string::trim(name));

DEFINE TABLE IF NOT EXISTS input SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS name ON input TYPE string;
DEFINE FIELD IF NOT EXISTS unit ON input TYPE record<unit>;
DEFINE FIELD IF NOT EXISTS input_type ON input TYPE record<input_type>;
-- The catalog is shared: a name typed in any project finds the same input, whatever its case.
-- Prices are never here; each project keeps its own in project_input.
DEFINE FIELD IF NOT EXISTS key ON input VALUE string::lowercase(string::trim(name));
DEFINE INDEX IF NOT EXISTS idx_input_key ON input COLUMNS key;
-- Its unified price index (INEI code, "21"): the same material in every project, so it lives
-- here; the fórmula polinómica groups inputs by it (budget/formula.rs).
DEFINE FIELD OVERWRITE iu ON input TYPE option<string>
  ASSERT $value = NONE OR string::matches($value, "^[0-9]{2}(-[1-9])?$");

-- Search while typing, in the database: each word of a name is indexed by its beginnings
-- (`edgengram`), without case or accents, so "conc 210" or "excavacion" find their names
-- through the index and only those travel (budget/catalog_*.surql). Names that start with what
-- is typed come from the `key` indexes.
DEFINE ANALYZER IF NOT EXISTS bix_words TOKENIZERS blank, punct FILTERS lowercase, ascii, edgengram(1, 12);
DEFINE INDEX IF NOT EXISTS idx_item_words ON item FIELDS name FULLTEXT ANALYZER bix_words BM25;
DEFINE INDEX IF NOT EXISTS idx_input_words ON input FIELDS name FULLTEXT ANALYZER bix_words BM25;
-- Trigrams of the lowercase name, so text inside a word is found too ("creto" → "concreto"); read
-- only when the searches by beginning find few names (catalog_items.surql).
DEFINE ANALYZER IF NOT EXISTS bix_trigrams TOKENIZERS blank, punct FILTERS lowercase, ascii, ngram(3, 3);
DEFINE INDEX IF NOT EXISTS idx_item_trigrams ON item FIELDS key FULLTEXT ANALYZER bix_trigrams BM25;
DEFINE INDEX IF NOT EXISTS idx_input_trigrams ON input FIELDS key FULLTEXT ANALYZER bix_trigrams BM25;

-- =========================================================================
-- 2. MASTER CATALOG
-- =========================================================================
-- The shared ACUs are the projects' own: each catalog partida (`item`) points to its uses
-- (`project_item.catalog`, indexed) and the one with the largest analysis is offered for
-- copying. Nothing is stored twice and nothing goes out of date; a copy is the project's own.

-- =========================================================================
-- 3. PROJECT AND PRICES
-- =========================================================================
DEFINE TABLE IF NOT EXISTS projects SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS name ON projects TYPE string;
DEFINE FIELD IF NOT EXISTS client ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS district ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS province ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS department ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS address ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS start_date ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS end_date ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS status ON projects TYPE option<string>;
-- Plazo de ejecución in calendar days, as the contract states it; overheads count its months
-- as days / 30 (budget/overhead.rs).
DEFINE FIELD IF NOT EXISTS term_days ON projects TYPE option<int>
  ASSERT $value = NONE OR ($value > 0 AND $value <= 36500);
-- Fórmula polinómica: the INEI geographic area (1 to 6) and the base month ("2025-03") whose
-- unified indices are Io. Read only by the formula's page (budget/formula_store.rs).
DEFINE FIELD IF NOT EXISTS formula_area ON projects TYPE option<int>
  ASSERT $value = NONE OR ($value >= 1 AND $value <= 6);
DEFINE FIELD IF NOT EXISTS formula_month ON projects TYPE option<string>
  ASSERT $value = NONE OR string::matches($value, "^[0-9]{4}-[0-9]{2}$");
-- Cronograma: the days of the week the works go on (bit 0 Monday … bit 6 Sunday; NONE: Monday
-- to Saturday) and the holidays ("2026-07-28"). Read only by the schedule (cronograma/store.rs).
DEFINE FIELD IF NOT EXISTS schedule_week ON projects TYPE option<int>
  ASSERT $value = NONE OR ($value >= 1 AND $value <= 127);
DEFINE FIELD IF NOT EXISTS schedule_holidays ON projects TYPE option<array<string>>;
-- Cronograma: the daily limits (most workers, machines, crews of one partida; fewest workers a
-- day). NONE: no limit. Read only by the schedule (cronograma/store.rs).
DEFINE FIELD IF NOT EXISTS schedule_workers ON projects TYPE option<number>
  ASSERT $value = NONE OR ($value > 0 AND $value <= 9999);
DEFINE FIELD IF NOT EXISTS schedule_machines ON projects TYPE option<number>
  ASSERT $value = NONE OR ($value > 0 AND $value <= 9999);
DEFINE FIELD IF NOT EXISTS schedule_crews ON projects TYPE option<int>
  ASSERT $value = NONE OR ($value >= 1 AND $value <= 99);
DEFINE FIELD IF NOT EXISTS schedule_least ON projects TYPE option<number>
  ASSERT $value = NONE OR ($value > 0 AND $value <= 9999);
-- Cronograma: the most and fewest of one labor or equipment input a day (NONE: no limit).
DEFINE FIELD IF NOT EXISTS schedule_resources ON projects TYPE array<object> DEFAULT [];
DEFINE FIELD IF NOT EXISTS schedule_resources.*.input ON projects TYPE record<project_input>;
DEFINE FIELD IF NOT EXISTS schedule_resources.*.most ON projects TYPE option<number>
  ASSERT $value = NONE OR ($value > 0 AND $value <= 9999);
DEFINE FIELD IF NOT EXISTS schedule_resources.*.least ON projects TYPE option<number>
  ASSERT $value = NONE OR ($value > 0 AND $value <= 9999);
-- «Verificar»: the fingerprint of the budget and of the schedule when each was last verified
-- with no error; printing asks for it to match what is on screen (verificacion.rs).
DEFINE FIELD IF NOT EXISTS verified_budget ON projects TYPE option<string>;
DEFINE FIELD IF NOT EXISTS verified_schedule ON projects TYPE option<string>;
DEFINE INDEX IF NOT EXISTS idx_projects_name ON projects COLUMNS name UNIQUE;

DEFINE TABLE IF NOT EXISTS project_input SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON project_input TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS input ON project_input TYPE record<input>;
DEFINE FIELD IF NOT EXISTS price ON project_input TYPE number
  DEFAULT 0
  ASSERT $value >= 0;
DEFINE INDEX IF NOT EXISTS idx_proj_inp ON project_input COLUMNS project, input
  UNIQUE;
-- Which projects use a catalog input (renames, cleanup).
DEFINE INDEX IF NOT EXISTS idx_project_input_input ON project_input COLUMNS input;

-- Gastos generales of a project: fixed and variable sections, each an ordered list of titles,
-- subtitles and rows. Partials and totals are not stored: budget/overhead.rs computes them
-- (quantity × months × share / 100 × price). Codes are not stored either: they follow the order.
DEFINE TABLE IF NOT EXISTS project_overhead SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON project_overhead TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS section ON project_overhead TYPE string
  ASSERT $value IN ["fixed", "variable"];
DEFINE FIELD IF NOT EXISTS position ON project_overhead TYPE int ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS kind ON project_overhead TYPE string
  ASSERT $value IN ["title", "subtitle", "row"];
DEFINE FIELD IF NOT EXISTS name ON project_overhead TYPE string;
DEFINE FIELD IF NOT EXISTS unit ON project_overhead TYPE option<string>;
DEFINE FIELD IF NOT EXISTS quantity ON project_overhead TYPE number DEFAULT 1 ASSERT $value >= 0;
-- NONE: the whole term in the variable section, no time factor in the fixed one.
DEFINE FIELD IF NOT EXISTS months ON project_overhead TYPE option<number>
  ASSERT $value = NONE OR ($value >= 0 AND $value <= 1200);
-- Participación, in percent.
DEFINE FIELD IF NOT EXISTS share ON project_overhead TYPE number DEFAULT 100
  ASSERT $value >= 0 AND $value <= 100;
DEFINE FIELD IF NOT EXISTS price ON project_overhead TYPE number DEFAULT 0 ASSERT $value >= 0;
-- Not unique: inserting shifts the positions after it one by one.
DEFINE INDEX IF NOT EXISTS idx_project_overhead ON project_overhead COLUMNS project, section, position;

-- Pie de presupuesto: the lines under the direct cost, in order. Each has an alias for formulas
-- and how it is computed (budget/footer.rs); amounts are never stored.
DEFINE TABLE IF NOT EXISTS project_footer SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON project_footer TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS position ON project_footer TYPE int ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS alias ON project_footer TYPE string
  ASSERT string::matches($value, "^[A-Z][A-Z0-9_]{0,11}$") AND $value != "CD";
DEFINE FIELD IF NOT EXISTS name ON project_footer TYPE string;
DEFINE FIELD IF NOT EXISTS method ON project_footer TYPE string
  ASSERT $value IN ["overhead", "manual", "percent", "formula"];
-- An amount (manual) or a percentage (percent).
DEFINE FIELD IF NOT EXISTS value ON project_footer TYPE number DEFAULT 0;
-- A percentage's base (empty: the direct cost) or the formula.
DEFINE FIELD IF NOT EXISTS formula ON project_footer TYPE string DEFAULT "";
-- Shown and printed in bold (subtotals, totals).
DEFINE FIELD IF NOT EXISTS highlight ON project_footer TYPE bool DEFAULT false;
-- The unified index its amount goes to in the fórmula polinómica (gastos generales and
-- utilidad: usually 39); NONE keeps it out (subtotals, IGV, the total).
DEFINE FIELD OVERWRITE iu ON project_footer TYPE option<string>
  ASSERT $value = NONE OR string::matches($value, "^[0-9]{2}(-[1-9])?$");
-- Not unique: an alias may repeat (an IGV for the works and one for the supervision); a
-- formula uses the nearest one above it.
DEFINE INDEX IF NOT EXISTS idx_project_footer ON project_footer COLUMNS project, position;

-- Pie templates of this database, for any project: its lines are kept inside it (one row per
-- template, read whole). Applying one copies the lines into project_footer.
DEFINE TABLE IF NOT EXISTS footer_template SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS name ON footer_template TYPE string;
DEFINE FIELD IF NOT EXISTS lines ON footer_template TYPE array<object> DEFAULT [];
DEFINE FIELD IF NOT EXISTS lines.*.position ON footer_template TYPE int;
DEFINE FIELD IF NOT EXISTS lines.*.alias ON footer_template TYPE string;
DEFINE FIELD IF NOT EXISTS lines.*.name ON footer_template TYPE string;
DEFINE FIELD IF NOT EXISTS lines.*.method ON footer_template TYPE string;
DEFINE FIELD IF NOT EXISTS lines.*.value ON footer_template TYPE number;
DEFINE FIELD IF NOT EXISTS lines.*.formula ON footer_template TYPE string;
DEFINE FIELD IF NOT EXISTS lines.*.highlight ON footer_template TYPE bool;
DEFINE FIELD IF NOT EXISTS lines.*.iu ON footer_template TYPE option<string>;
DEFINE INDEX IF NOT EXISTS idx_footer_template_name ON footer_template COLUMNS name UNIQUE;

-- Overhead templates of this database, for any project: its rows are kept inside it (one row per
-- template, read whole). Applying one copies the rows into project_overhead.
DEFINE TABLE IF NOT EXISTS overhead_template SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS name ON overhead_template TYPE string;
DEFINE FIELD IF NOT EXISTS rows ON overhead_template TYPE array<object> DEFAULT [];
DEFINE FIELD IF NOT EXISTS rows.*.section ON overhead_template TYPE string;
DEFINE FIELD IF NOT EXISTS rows.*.position ON overhead_template TYPE int;
DEFINE FIELD IF NOT EXISTS rows.*.kind ON overhead_template TYPE string;
DEFINE FIELD IF NOT EXISTS rows.*.name ON overhead_template TYPE string;
DEFINE FIELD IF NOT EXISTS rows.*.unit ON overhead_template TYPE option<string>;
DEFINE FIELD IF NOT EXISTS rows.*.quantity ON overhead_template TYPE number;
DEFINE FIELD IF NOT EXISTS rows.*.months ON overhead_template TYPE option<number>;
DEFINE FIELD IF NOT EXISTS rows.*.share ON overhead_template TYPE number;
DEFINE FIELD IF NOT EXISTS rows.*.price ON overhead_template TYPE number;
DEFINE INDEX IF NOT EXISTS idx_overhead_template_name ON overhead_template COLUMNS name UNIQUE;

-- Steel bars of this database, for any project: what a new row of a metrado de acero starts
-- with (the row keeps its own copy). Diameter in millimetres, weight in kilos per metre, hook
-- and splice in metres.
DEFINE TABLE IF NOT EXISTS steel_bar SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS name ON steel_bar TYPE string;
DEFINE FIELD IF NOT EXISTS diameter ON steel_bar TYPE number ASSERT $value > 0;
DEFINE FIELD IF NOT EXISTS weight ON steel_bar TYPE number ASSERT $value > 0;
DEFINE FIELD IF NOT EXISTS hook ON steel_bar TYPE number DEFAULT 0 ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS splice ON steel_bar TYPE number DEFAULT 0 ASSERT $value >= 0;
DEFINE INDEX IF NOT EXISTS idx_steel_bar_name ON steel_bar COLUMNS name UNIQUE;

-- =========================================================================
-- 4. PROJECT ITEMS AND ACUs
-- =========================================================================
DEFINE TABLE IF NOT EXISTS project_item SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON project_item TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS item ON project_item TYPE string;
DEFINE FIELD IF NOT EXISTS productivity ON project_item TYPE number
  DEFAULT 1
  ASSERT $value > 0;
DEFINE FIELD IF NOT EXISTS total_quantity ON project_item TYPE number
  DEFAULT 0
  ASSERT $value >= 0;
-- Unit and total costs are not stored: BIX computes them when it reads the budget
-- (budget/costs.rs), so a price or yield change is one write.
DEFINE FIELD IF NOT EXISTS quantities ON project_item TYPE array<object>
  DEFAULT [];
DEFINE FIELD IF NOT EXISTS quantities.*.description ON project_item TYPE string;
-- «N.° veces».
DEFINE FIELD IF NOT EXISTS quantities.*.times ON project_item TYPE number ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS quantities.*.count ON project_item TYPE number ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS quantities.*.length ON project_item TYPE option<number>
  ASSERT $value = NONE OR $value >= 0;
DEFINE FIELD IF NOT EXISTS quantities.*.width ON project_item TYPE option<number>
  ASSERT $value = NONE OR $value >= 0;
DEFINE FIELD IF NOT EXISTS quantities.*.height ON project_item TYPE option<number>
  ASSERT $value = NONE OR $value >= 0;
-- In place of the dimensions: the row's own variables and what they give (budget/measurement.rs).
DEFINE FIELD IF NOT EXISTS quantities.*.formula ON project_item TYPE option<string>;
-- Metrado de acero: groups of equal bars; the partida's metrado is their weight in kilos
-- (budget/steel.rs). A partida has these rows or `quantities`, never both (steel.surql,
-- measurements.surql).
DEFINE FIELD IF NOT EXISTS steel ON project_item TYPE array<object> DEFAULT [];
DEFINE FIELD IF NOT EXISTS steel.*.description ON project_item TYPE string;
DEFINE FIELD IF NOT EXISTS steel.*.similar ON project_item TYPE number ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS steel.*.count ON project_item TYPE number ASSERT $value >= 0;
-- The bar as the catalog had it when the row was written: its name and kilos per metre.
DEFINE FIELD IF NOT EXISTS steel.*.bar ON project_item TYPE string;
DEFINE FIELD IF NOT EXISTS steel.*.weight ON project_item TYPE number ASSERT $value >= 0;
-- Metres: the straight bar, each hook and each splice. A flag keeps the values of the hooks
-- or splices that do not count.
DEFINE FIELD IF NOT EXISTS steel.*.length ON project_item TYPE number ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS steel.*.hooks ON project_item TYPE bool;
DEFINE FIELD IF NOT EXISTS steel.*.hook_count ON project_item TYPE number ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS steel.*.hook_length ON project_item TYPE number ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS steel.*.splices ON project_item TYPE bool;
DEFINE FIELD IF NOT EXISTS steel.*.splice_count ON project_item TYPE number ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS steel.*.splice_length ON project_item TYPE number ASSERT $value >= 0;
-- Hierarchy: titles group subtitles and items; code is 01, 01.02, 01.02.03...
-- code is optional: a subitem has none.
-- A subitem is a partida used only inside other partidas' ACU (project_sub): it has no code,
-- no title and no place in the sheet or its totals.
DEFINE FIELD OVERWRITE kind ON project_item TYPE string
  DEFAULT "item"
  ASSERT $value IN ["title", "item", "subitem"];
DEFINE FIELD IF NOT EXISTS code ON project_item TYPE option<string>
  ASSERT $value = NONE OR string::matches($value, "^[0-9]{2}([.][0-9]{2})*$");
DEFINE FIELD IF NOT EXISTS parent ON project_item TYPE option<record<project_item>>;
DEFINE FIELD IF NOT EXISTS unit ON project_item TYPE option<string>;
-- Technical specifications of the row (titles and items).
DEFINE FIELD IF NOT EXISTS specs ON project_item TYPE option<string>;
-- Working hours per day used with crews; NONE means 8.
DEFINE FIELD IF NOT EXISTS hours_per_day ON project_item TYPE option<number>
  ASSERT $value = NONE OR ($value > 0 AND $value <= 24);
DEFINE INDEX IF NOT EXISTS idx_project_item_code ON project_item COLUMNS project, code
  UNIQUE;
-- Children of a title: sibling shifts, next free code and subtree renames.
DEFINE INDEX IF NOT EXISTS idx_project_item_parent ON project_item COLUMNS parent;
-- The same partida in other projects (whatever its case): ACU copies and AI examples.
DEFINE FIELD IF NOT EXISTS key ON project_item VALUE string::lowercase(string::trim(item));
DEFINE INDEX IF NOT EXISTS idx_project_item_key ON project_item COLUMNS key;
-- The catalog partida this row is (items only). The queries that name a row set it
-- (`fn::catalog_of`), so code shifts and cost updates never touch it.
DEFINE FIELD OVERWRITE catalog ON project_item TYPE option<record<item>>;
-- Every use of a catalog partida: copy sources, suggestions and cleanup.
DEFINE INDEX IF NOT EXISTS idx_project_item_catalog ON project_item COLUMNS catalog;

DEFINE TABLE IF NOT EXISTS project_acu TYPE RELATION IN project_item OUT project_input SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS crew_size ON project_acu TYPE number
  DEFAULT 0
  ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS quantity ON project_acu TYPE number
  DEFAULT 0
  ASSERT $value >= 0;
-- Waste percentage applied to the quantity (materials); NONE means 0.
DEFINE FIELD IF NOT EXISTS waste ON project_acu TYPE option<number>
  ASSERT $value = NONE OR $value >= 0;
-- Prices and partial costs are computed on read (budget/costs.rs), never stored.
-- The rows of an item (loading, copying, deleting) and of an input (merging, deleting):
-- without these each of them reads the whole table.
-- (The rows of an item are read through idx_project_acu_pair, whose first column is `in`.)
DEFINE INDEX IF NOT EXISTS idx_project_acu_out ON project_acu COLUMNS out;
-- One row per input in each partida (idx_project_acu_pair, in unique.surql). Amounts moved
-- onto an input the partida already uses (joining two inputs) add up
-- in that row so its cost is the sum of both, read as budget/costs.rs reads it.
DEFINE FUNCTION OVERWRITE fn::join_acu_row(
  $item: record<project_item>,
  $input: record<project_input>,
  $quantity: number,
  $crew: number,
  $waste: option<number>
) {
  -- By the graph: the callers loop, and inside a FOR a `WHERE in = $item` reads the whole table
  -- (80 ms per row at 30 000 rows). This reads only the partida's own rows.
  LET $row = (SELECT id, quantity, crew_size, waste FROM $item->project_acu WHERE out = $input LIMIT 1)[0];
  IF $row = NONE {
    RELATE $item -> project_acu -> $input SET quantity = $quantity, crew_size = $crew, waste = $waste;
    RETURN NONE;
  };
  -- A %mo row is a share of the labor: only its percentage counts.
  IF string::trim($input.input.unit.name ?? "") = "%mo" {
    UPDATE $row.id SET quantity = $row.quantity + $quantity;
    RETURN NONE;
  };
  -- Amount per unit of the partida: a crew yields crew × hours / productivity (nothing
  -- without a yield), any other row its quantity. Both rows of the same kind add up as they are.
  LET $kept_crew = $row.crew_size > 0;
  LET $added_crew = $crew > 0;
  LET $hours = <float> ($item.hours_per_day ?? 8);
  LET $productivity = <float> ($item.productivity ?? 0);
  LET $per_crew = IF $kept_crew = $added_crew { 1f } ELSE IF $hours > 0 AND $productivity > 0 { $hours / $productivity } ELSE { 0f };
  LET $kept = IF $kept_crew { $row.crew_size * $per_crew } ELSE { $row.quantity };
  LET $added = IF $added_crew { $crew * $per_crew } ELSE { $quantity };
  LET $total = <float> ($kept + $added);
  -- The waste is weighted by amount, so the cost stays the same.
  LET $joined_waste = IF $total > 0 { ($kept * ($row.waste ?? 0) + $added * ($waste ?? 0)) / $total } ELSE { $row.waste };
  IF $kept_crew = $added_crew {
    UPDATE $row.id SET
      quantity = $row.quantity + $quantity,
      crew_size = $row.crew_size + $crew,
      waste = $joined_waste;
  } ELSE IF $per_crew > 0 {
    -- A crew and a quantity: one crew yielding both amounts at this partida's yield.
    UPDATE $row.id SET crew_size = $total / $per_crew, quantity = $total, waste = $joined_waste;
  } ELSE {
    -- Without a yield the crew costs nothing: the quantity is all the cost.
    UPDATE $row.id SET crew_size = 0, quantity = $total, waste = $joined_waste;
  };
  RETURN NONE;
};

-- A partida used inside another partida's ACU (in → out): it adds quantity × (1 + waste / 100)
-- × the unit cost of `out`, computed on read like every cost. Its own table, so a budget
-- without subpartidas reads one empty index range and nothing else. No events: the queries
-- that write it (add_sub, save_sub, delete_sub) check the project, titles and cycles.
DEFINE TABLE IF NOT EXISTS project_sub TYPE RELATION IN project_item OUT project_item SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON project_sub TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS quantity ON project_sub TYPE number
  DEFAULT 0
  ASSERT $value >= 0;
DEFINE FIELD IF NOT EXISTS waste ON project_sub TYPE option<number>
  ASSERT $value = NONE OR $value >= 0;
-- The load reads a project's rows; deleting a partida asks who calls it. (A partida's own
-- rows are read through idx_project_sub_pair, in unique.surql, whose first column is `in`.)
DEFINE INDEX IF NOT EXISTS idx_project_sub_project ON project_sub COLUMNS project;
DEFINE INDEX IF NOT EXISTS idx_project_sub_out ON project_sub COLUMNS out;

-- Copying an analysis (copy_acu, add_sub): another project's ACU becomes this project's own
-- copy, to change freely; the source stays as it is. A function body is planned before its
-- arguments are known, so a WHERE in these would read whole tables: budget/copy_into.surql reads
-- what they need at the top of the request, by index, and passes it as $plan.

-- Of $namesakes (this project's partidas with the names in play: id, key, unit, kind), the one
-- standing for $used (a partida of any project): itself when it is here, else the one with its
-- name and unit (a subpartida first), else none.
DEFINE FUNCTION OVERWRITE fn::partida_for($project: record<projects>, $used: record<project_item>, $namesakes: array) -> option<record<project_item>> {
  IF $used.project = $project {
    RETURN $used;
  };
  LET $key = $used.key;
  LET $unit = $used.unit;
  LET $rows = $namesakes.filter(|$row| $row.key = $key AND $row.unit = $unit);
  RETURN ($rows.find(|$row| $row.kind = "subitem") ?? $rows[0]).id;
};

-- The input rows of $from added to $to (rows $to has already stay), onto this project's inputs:
-- $inputs (id, input, key) holds one for every catalog input or name the rows use.
DEFINE FUNCTION OVERWRITE fn::copy_acu_rows($to: record<project_item>, $from: record<project_item>, $inputs: array) {
  FOR $row IN (SELECT out.input AS input, out.input.key AS key, quantity, crew_size, waste FROM $from->project_acu) {
    LET $target = ($inputs.find(|$have| $have.input = $row.input) ?? $inputs.find(|$have| $have.key = $row.key)).id;
    IF array::len(SELECT VALUE id FROM $to->project_acu WHERE out = $target LIMIT 1) = 0 {
      RELATE $to -> project_acu -> $target SET
        quantity = $row.quantity,
        crew_size = $row.crew_size,
        waste = $row.waste;
    };
  };
  RETURN NONE;
};

-- A subpartida row $in → $out unless $in has it already; refused when it would close a cycle.
DEFINE FUNCTION OVERWRITE fn::relate_sub($project: record<projects>, $in: record<project_item>, $out: record<project_item>, $quantity: number, $waste: option<number>) {
  IF $in = $out OR $out.{..+collect}(->project_sub->project_item) CONTAINS $in {
    THROW string::concat("rule:cycle_copy|", $out.item, "|", $in.item);
  };
  IF array::len(SELECT VALUE id FROM $in->project_sub WHERE out = $out LIMIT 1) = 0 {
    RELATE $in -> project_sub -> $out SET project = $project, quantity = $quantity, waste = $waste;
  };
  RETURN NONE;
};

-- Copies into $item the yield, ACU and subpartidas of $source, at any depth. A subpartida this
-- project already has (same name and unit) is used as it is, with its own ACU and prices; one
-- it lacks ($plan.missing) is created as a subpartida with a copy of its analysis.
DEFINE FUNCTION OVERWRITE fn::copy_acu($project: record<projects>, $item: record<project_item>, $source: record<project_item>, $plan: object) {
  UPDATE $item SET productivity = $source.productivity, hours_per_day = $source.hours_per_day;
  fn::copy_acu_rows($item, $source, $plan.inputs);
  -- Two sources with one name and unit become one subpartida, with the id chosen here.
  LET $pairs = array::distinct($plan.missing.map(|$used| [$used.key, $used.unit]));
  LET $copies = $pairs.map(|$pair| {
    from: $plan.missing.find(|$used| $used.key = $pair[0] AND $used.unit = $pair[1]),
    to: type::record("project_item", rand::uuid())
  });
  FOR $copy IN $copies {
    LET $used = $copy.from;
    LET $to = $copy.to;
    CREATE $to SET
      project = $project,
      kind = "subitem",
      item = $used.item,
      unit = $used.unit,
      productivity = $used.productivity,
      hours_per_day = $used.hours_per_day,
      specs = $used.specs,
      catalog = $used.catalog;
    fn::copy_acu_rows($to, $used, $plan.inputs);
  };
  LET $namesakes = array::concat(
    $plan.namesakes,
    $copies.map(|$copy| { id: $copy.to, key: $copy.from.key, unit: $copy.from.unit, kind: "subitem" })
  );
  -- The subpartida rows of the source and of each copied subpartida, onto this project's ones.
  FOR $from IN array::concat([$source], $plan.missing) {
    LET $to = IF $from = $source { $item } ELSE { fn::partida_for($project, $from, $namesakes) };
    FOR $row IN (SELECT out, quantity, waste FROM $from->project_sub) {
      LET $out = fn::partida_for($project, $row.out, $namesakes);
      IF $out != NONE {
        fn::relate_sub($project, $to, $out, $row.quantity, $row.waste);
      };
    };
  };
  RETURN NONE;
};

-- =========================================================================
-- 4b. FÓRMULA POLINÓMICA
-- =========================================================================
-- Nothing here is read with the budget: the formula's page reads it when it opens
-- (budget/formula_store.rs). Coefficients are never stored: budget/formula.rs computes them.
-- The unified price indices of the INEI, shared by every project of the database and imported
-- from a file: their names by code (unified_index:⟨21⟩), their values by month and geographic
-- area (unified_index_value:⟨2025-03_21_2⟩, so a month imported again replaces its values),
-- and the months that have values.
DEFINE TABLE IF NOT EXISTS unified_index SCHEMAFULL;
DEFINE FIELD OVERWRITE code ON unified_index TYPE string ASSERT string::matches($value, "^[0-9]{2}(-[1-9])?$");
DEFINE FIELD IF NOT EXISTS name ON unified_index TYPE string;
DEFINE TABLE IF NOT EXISTS unified_index_value SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS month ON unified_index_value TYPE string ASSERT string::matches($value, "^[0-9]{4}-[0-9]{2}$");
DEFINE FIELD OVERWRITE code ON unified_index_value TYPE string ASSERT string::matches($value, "^[0-9]{2}(-[1-9])?$");
DEFINE FIELD IF NOT EXISTS area ON unified_index_value TYPE int ASSERT $value >= 1 AND $value <= 6;
DEFINE FIELD IF NOT EXISTS value ON unified_index_value TYPE number ASSERT $value > 0;
-- One month and area: the base values (Io) and the ones a K is computed with (Ir).
DEFINE INDEX IF NOT EXISTS idx_unified_index_value ON unified_index_value COLUMNS month, area;
DEFINE TABLE IF NOT EXISTS unified_index_month SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS month ON unified_index_month TYPE string;
-- A project's monomials, in order: each symbol with the indices it groups. None: the grouping
-- BIX proposes.
DEFINE TABLE IF NOT EXISTS project_monomial SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON project_monomial TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS position ON project_monomial TYPE int;
DEFINE FIELD IF NOT EXISTS symbol ON project_monomial TYPE string;
DEFINE FIELD IF NOT EXISTS codes ON project_monomial TYPE array<string>;
DEFINE INDEX IF NOT EXISTS idx_project_monomial ON project_monomial COLUMNS project, position;

-- =========================================================================
-- 4c. CRONOGRAMA
-- =========================================================================
-- What the user set for a partida of the schedule; a partida with nothing set has no row.
-- Durations, dates and holguras are never stored: cronograma/ruta_critica.rs computes them.
-- Not read with the budget: the schedule reads it when it opens (cronograma/store.rs).
DEFINE TABLE IF NOT EXISTS project_task SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON project_task TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS item ON project_task TYPE record<project_item>;
-- Working days typed by hand (0: a hito); NONE: metrado ÷ (rendimiento × incidencia).
DEFINE FIELD IF NOT EXISTS days ON project_task TYPE option<int> ASSERT $value = NONE OR ($value >= 0 AND $value <= 36500);
-- Incidencia: cuadrillas at work a day (0.3: a part of the day); NONE: one.
DEFINE FIELD OVERWRITE crews ON project_task TYPE option<number> ASSERT $value = NONE OR ($value >= 0.01 AND $value <= 99);
-- Predecesoras: the partida before, fs/ss/ff/sf and the desfase in working days.
DEFINE FIELD IF NOT EXISTS links ON project_task TYPE array<object> DEFAULT [];
DEFINE FIELD IF NOT EXISTS links.*.from ON project_task TYPE record<project_item>;
DEFINE FIELD IF NOT EXISTS links.*.kind ON project_task TYPE string ASSERT $value IN ["fs", "ss", "ff", "sf"];
DEFINE FIELD IF NOT EXISTS links.*.lag ON project_task TYPE int;
DEFINE FIELD IF NOT EXISTS links.*.calendar ON project_task TYPE option<bool>;
-- «No comenzar antes de» ("2026-03-15").
DEFINE FIELD IF NOT EXISTS start ON project_task TYPE option<string>;
-- Avance real, 0 to 100 %.
DEFINE FIELD IF NOT EXISTS progress ON project_task TYPE option<number> ASSERT $value = NONE OR ($value >= 0 AND $value <= 100);
DEFINE INDEX IF NOT EXISTS idx_project_task ON project_task COLUMNS project, item;
DEFINE INDEX IF NOT EXISTS idx_project_task_item ON project_task COLUMNS item;

-- =========================================================================
-- 5. AI MEMORY
-- =========================================================================
-- Each assistant's conversation per project (scope: budget, inputs, acu, measurements, specs),
-- so a request can refer to earlier ones and the chat survives closing BIX.
DEFINE TABLE IF NOT EXISTS ai_message SCHEMAFULL;
DEFINE FIELD IF NOT EXISTS project ON ai_message TYPE record<projects>;
DEFINE FIELD IF NOT EXISTS scope ON ai_message TYPE string;
-- What the question was about, e.g. "2.1.1 Muro de soga".
DEFINE FIELD IF NOT EXISTS about ON ai_message TYPE string;
DEFINE FIELD IF NOT EXISTS question ON ai_message TYPE string;
-- The answer with a summary of the changes it proposed.
DEFINE FIELD IF NOT EXISTS answer ON ai_message TYPE string;
DEFINE FIELD IF NOT EXISTS outcome ON ai_message TYPE string
  ASSERT $value IN ["proposed", "answered", "applied", "discarded", "failed"];
DEFINE FIELD IF NOT EXISTS created ON ai_message TYPE datetime DEFAULT time::now();
DEFINE INDEX IF NOT EXISTS idx_ai_message_chat ON ai_message COLUMNS project, scope, created;
