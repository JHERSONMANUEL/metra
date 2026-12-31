-- =========================================================================
-- Metra schema for Turso (SQLite dialect). One file per database.
--
-- Conventions:
--  * `id` is the text `table:key` (metra_comun::RecordId); every link column holds the same text.
--  * Lists and objects inside a row (quantities, steel, links…) are JSON text columns.
--  * `key` columns are the lowercase, trimmed name, and `folded` the lowercase name without
--    accents, written by Rust (metra_comun::texto::key / fold): SQLite's lower() is ASCII only.
--  * The relation tables project_acu and project_sub join `src` (the partida) to `dst`.
--  * The rules the database refuses are CHECKs and triggers that raise `rule:<key>` (rule.rs).
-- =========================================================================

CREATE TABLE IF NOT EXISTS bix_meta (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL
);

-- 1. MASTER DICTIONARIES ----------------------------------------------------
-- Shared catalogs, one row per name: every project points to them and keeps only its own prices,
-- codes and quantities.
CREATE TABLE IF NOT EXISTS unit (
  id TEXT PRIMARY KEY NOT NULL,
  -- Always trimmed and lower case, whoever writes it: "HM" and "hm" are one unit.
  name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS input_type (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  -- Display order of the fixed types seeded by catalog.sql.
  position INTEGER NOT NULL
);

-- Catalog of partidas: one per name (whatever its case) and unit, shared by every project.
CREATE TABLE IF NOT EXISTS item (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  unit TEXT,
  key TEXT NOT NULL,
  folded TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_item_unit ON item(unit);

CREATE TABLE IF NOT EXISTS input (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  unit TEXT NOT NULL,
  input_type TEXT NOT NULL,
  key TEXT NOT NULL,
  folded TEXT NOT NULL DEFAULT '',
  -- Its unified price index (INEI code, "21"): the same material in every project; the fórmula
  -- polinómica groups inputs by it.
  iu TEXT CHECK (iu IS NULL OR iu GLOB '[0-9][0-9]' OR iu GLOB '[0-9][0-9]-[1-9]')
);
CREATE INDEX IF NOT EXISTS idx_input_unit ON input(unit);
CREATE INDEX IF NOT EXISTS idx_input_iu ON input(iu) WHERE iu IS NOT NULL;

-- 3. PROJECT AND PRICES -----------------------------------------------------
CREATE TABLE IF NOT EXISTS projects (
  id TEXT PRIMARY KEY NOT NULL,
  -- Short, unique referential identifier shown in the project list and tabs (not printed).
  reference_name TEXT NOT NULL,
  -- Full official project name printed on PDF/Excel reports (optional; falls back to `reference_name`).
  project_name TEXT,
  -- Accent-folded lowercase search key (`reference_name + project_name + client`), written by Rust.
  folded TEXT NOT NULL DEFAULT '',
  client TEXT,
  district TEXT,
  province TEXT,
  department TEXT,
  address TEXT,
  elaboration_date TEXT,
  start_date TEXT,
  end_date TEXT,
  status TEXT,
  -- Mirror of the budget's footer TOTAL, written only when the budget is left (and before
  -- printing or verifying): the list shows it without opening the project.
  budget_total REAL,
  -- Plazo de ejecución in calendar days; overheads count its months as days / 30.
  term_days INTEGER CHECK (term_days IS NULL OR (term_days > 0 AND term_days <= 36500)),
  -- Fórmula polinómica: the INEI geographic area (1 to 6) and the base month ("2025-03").
  formula_area INTEGER CHECK (formula_area IS NULL OR (formula_area >= 1 AND formula_area <= 6)),
  formula_month TEXT CHECK (formula_month IS NULL OR formula_month GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'),
  -- Cronograma: the days of the week the works go on (bit 0 Monday … bit 6 Sunday; NULL: Monday
  -- to Saturday) and the holidays (JSON list of "2026-07-28").
  schedule_week INTEGER CHECK (schedule_week IS NULL OR (schedule_week >= 1 AND schedule_week <= 127)),
  schedule_holidays TEXT CHECK (schedule_holidays IS NULL OR json_valid(schedule_holidays)),
  -- Cronograma: the daily limits (NULL: no limit).
  schedule_workers REAL CHECK (schedule_workers IS NULL OR (schedule_workers > 0 AND schedule_workers <= 9999)),
  schedule_machines REAL CHECK (schedule_machines IS NULL OR (schedule_machines > 0 AND schedule_machines <= 9999)),
  schedule_crews INTEGER CHECK (schedule_crews IS NULL OR (schedule_crews >= 1 AND schedule_crews <= 99)),
  schedule_least REAL CHECK (schedule_least IS NULL OR (schedule_least > 0 AND schedule_least <= 9999)),
  -- Cronograma: the most and fewest of one labor or equipment input a day, a JSON list of
  -- { input: "project_input:…", most: n|null, least: n|null }.
  schedule_resources TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(schedule_resources)),
  -- «Verificar»: the fingerprint of the budget and of the schedule when each was last verified.
  verified_budget TEXT,
  verified_schedule TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_projects_reference_name ON projects(reference_name);
CREATE INDEX IF NOT EXISTS idx_projects_folded ON projects(folded);

CREATE TABLE IF NOT EXISTS project_input (
  id TEXT PRIMARY KEY NOT NULL,
  project TEXT NOT NULL,
  input TEXT NOT NULL,
  price REAL NOT NULL DEFAULT 0 CHECK (price >= 0)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_proj_inp ON project_input(project, input);
-- Which projects use a catalog input (renames, cleanup).
CREATE INDEX IF NOT EXISTS idx_project_input_input ON project_input(input);

-- Gastos generales of a project: fixed and variable sections, each an ordered list of titles,
-- subtitles and rows. Partials and totals are not stored.
CREATE TABLE IF NOT EXISTS project_overhead (
  id TEXT PRIMARY KEY NOT NULL,
  project TEXT NOT NULL,
  section TEXT NOT NULL CHECK (section IN ('fixed', 'variable')),
  position INTEGER NOT NULL CHECK (position >= 0),
  kind TEXT NOT NULL CHECK (kind IN ('title', 'subtitle', 'row')),
  name TEXT NOT NULL,
  unit TEXT,
  quantity REAL NOT NULL DEFAULT 1 CHECK (quantity >= 0),
  -- NULL: the whole term in the variable section, no time factor in the fixed one.
  months REAL CHECK (months IS NULL OR (months >= 0 AND months <= 1200)),
  -- Participación, in percent.
  share REAL NOT NULL DEFAULT 100 CHECK (share >= 0 AND share <= 100),
  price REAL NOT NULL DEFAULT 0 CHECK (price >= 0)
);
-- Not unique: inserting shifts the positions after it one by one.
CREATE INDEX IF NOT EXISTS idx_project_overhead ON project_overhead(project, section, position);

-- Pie de presupuesto: the lines under the direct cost, in order.
CREATE TABLE IF NOT EXISTS project_footer (
  id TEXT PRIMARY KEY NOT NULL,
  project TEXT NOT NULL,
  position INTEGER NOT NULL CHECK (position >= 0),
  alias TEXT NOT NULL CHECK (alias <> 'CD' AND length(alias) BETWEEN 1 AND 12 AND alias NOT GLOB '*[^A-Z0-9_]*' AND alias GLOB '[A-Z]*'),
  name TEXT NOT NULL,
  method TEXT NOT NULL CHECK (method IN ('overhead', 'manual', 'percent', 'formula')),
  -- An amount (manual) or a percentage (percent).
  value REAL NOT NULL DEFAULT 0,
  -- A percentage's base (empty: the direct cost) or the formula.
  formula TEXT NOT NULL DEFAULT '',
  -- Shown and printed in bold (subtotals, totals).
  highlight INTEGER NOT NULL DEFAULT 0,
  -- The unified index its amount goes to in the fórmula polinómica; NULL keeps it out.
  iu TEXT CHECK (iu IS NULL OR iu GLOB '[0-9][0-9]' OR iu GLOB '[0-9][0-9]-[1-9]')
);
-- Not unique: an alias may repeat; a formula uses the nearest one above it.
CREATE INDEX IF NOT EXISTS idx_project_footer ON project_footer(project, position);
CREATE INDEX IF NOT EXISTS idx_project_footer_iu ON project_footer(iu) WHERE iu IS NOT NULL;

-- Pie templates of this database, for any project: its lines (JSON list of { position, alias,
-- name, method, value, formula, highlight, iu }) are kept inside it, read whole.
CREATE TABLE IF NOT EXISTS footer_template (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  lines TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(lines))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_footer_template_name ON footer_template(name);

-- Overhead templates: its rows (JSON list of { section, position, kind, name, unit, quantity,
-- months, share, price }) are kept inside it, read whole.
CREATE TABLE IF NOT EXISTS overhead_template (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  rows TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(rows))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_overhead_template_name ON overhead_template(name);

-- Steel bars of this database, for any project: what a new row of a metrado de acero starts
-- with. Diameter in millimetres, weight in kilos per metre, hook and splice in metres.
CREATE TABLE IF NOT EXISTS steel_bar (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  diameter REAL NOT NULL CHECK (diameter > 0),
  weight REAL NOT NULL CHECK (weight > 0),
  hook REAL NOT NULL DEFAULT 0 CHECK (hook >= 0),
  splice REAL NOT NULL DEFAULT 0 CHECK (splice >= 0)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_steel_bar_name ON steel_bar(name);

-- 4. PROJECT ITEMS AND ACUs -------------------------------------------------
CREATE TABLE IF NOT EXISTS project_item (
  id TEXT PRIMARY KEY NOT NULL,
  project TEXT NOT NULL,
  item TEXT NOT NULL,
  -- The partida's name as a lookup key (lowercase, trimmed), written by Rust.
  key TEXT NOT NULL,
  productivity REAL NOT NULL DEFAULT 1 CHECK (productivity > 0),
  total_quantity REAL NOT NULL DEFAULT 0 CHECK (total_quantity >= 0),
  -- Metrado rows (JSON list of { description, times, count, length, width, height, formula }).
  -- Unit and total costs are not stored: they are computed when the budget is read.
  quantities TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(quantities)),
  -- Metrado de acero (JSON list); a partida has these rows or `quantities`, never both.
  steel TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(steel)),
  -- A subitem is a partida used only inside other partidas' ACU (project_sub): no code, no
  -- title and no place in the sheet or its totals.
  kind TEXT NOT NULL DEFAULT 'item' CHECK (kind IN ('title', 'item', 'subitem')),
  -- Titles group subtitles and items; code is 01, 01.02, 01.02.03… (optional: a subitem has none).
  code TEXT CHECK (code IS NULL OR (
    code NOT GLOB '*[^0-9.]*' AND length(code) % 3 = 2 AND code NOT GLOB '*[0-9][0-9][0-9]*'
    AND code NOT GLOB '*..*' AND code NOT GLOB '.*' AND code NOT GLOB '*.')),
  parent TEXT,
  unit TEXT,
  -- Technical specifications of the row (titles and items).
  specs TEXT,
  -- Working hours per day used with crews; NULL means 8.
  hours_per_day REAL CHECK (hours_per_day IS NULL OR (hours_per_day > 0 AND hours_per_day <= 24)),
  -- The catalog partida this row is (items only); the queries that name a row set it.
  catalog TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_project_item_code ON project_item(project, code);
-- Children of a title: sibling shifts, next free code and subtree renames.
CREATE INDEX IF NOT EXISTS idx_project_item_parent ON project_item(parent);
CREATE INDEX IF NOT EXISTS idx_project_item_root ON project_item(project) WHERE parent IS NULL;
-- The same partida in other projects (whatever its case): ACU copies and AI examples.
CREATE INDEX IF NOT EXISTS idx_project_item_key ON project_item(key);
-- Every use of a catalog partida: copy sources, suggestions and cleanup.
CREATE INDEX IF NOT EXISTS idx_project_item_catalog ON project_item(catalog);

-- The ACU: an input (`dst`, a project_input) used by a partida (`src`, a project_item).
CREATE TABLE IF NOT EXISTS project_acu (
  id TEXT PRIMARY KEY NOT NULL,
  src TEXT NOT NULL,
  dst TEXT NOT NULL,
  -- Filled from the partida's project when left NULL (trigger below).
  project TEXT,
  crew_size REAL NOT NULL DEFAULT 0 CHECK (crew_size >= 0),
  quantity REAL NOT NULL DEFAULT 0 CHECK (quantity >= 0),
  -- Waste percentage applied to the quantity (materials); NULL means 0.
  waste REAL CHECK (waste IS NULL OR waste >= 0)
);
CREATE INDEX IF NOT EXISTS idx_project_acu_project ON project_acu(project);
CREATE INDEX IF NOT EXISTS idx_project_acu_out ON project_acu(dst);
-- One row per input in each partida; its first column also finds a partida's rows.
CREATE UNIQUE INDEX IF NOT EXISTS idx_project_acu_pair ON project_acu(src, dst);

-- A partida used inside another partida's ACU (src → dst): it adds quantity × (1 + waste / 100)
-- × the unit cost of `dst`, computed on read like every cost.
CREATE TABLE IF NOT EXISTS project_sub (
  id TEXT PRIMARY KEY NOT NULL,
  src TEXT NOT NULL,
  dst TEXT NOT NULL,
  project TEXT NOT NULL,
  quantity REAL NOT NULL DEFAULT 0 CHECK (quantity >= 0),
  waste REAL CHECK (waste IS NULL OR waste >= 0)
);
CREATE INDEX IF NOT EXISTS idx_project_sub_project ON project_sub(project);
CREATE INDEX IF NOT EXISTS idx_project_sub_out ON project_sub(dst);
CREATE UNIQUE INDEX IF NOT EXISTS idx_project_sub_pair ON project_sub(src, dst);

-- 4b. FÓRMULA POLINÓMICA ----------------------------------------------------
-- The unified price indices of the INEI, shared by every project of the database: their names by
-- code, their values by month and geographic area, and the months that have values.
CREATE TABLE IF NOT EXISTS unified_index (
  id TEXT PRIMARY KEY NOT NULL,
  code TEXT NOT NULL CHECK (code GLOB '[0-9][0-9]' OR code GLOB '[0-9][0-9]-[1-9]'),
  name TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_unified_index_code ON unified_index(code);

CREATE TABLE IF NOT EXISTS unified_index_value (
  id TEXT PRIMARY KEY NOT NULL,
  month TEXT NOT NULL CHECK (month GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'),
  code TEXT NOT NULL CHECK (code GLOB '[0-9][0-9]' OR code GLOB '[0-9][0-9]-[1-9]'),
  area INTEGER NOT NULL CHECK (area >= 1 AND area <= 6),
  value REAL NOT NULL CHECK (value > 0)
);
-- One month and area: the base values (Io) and the ones a K is computed with (Ir).
CREATE UNIQUE INDEX IF NOT EXISTS idx_unified_index_value ON unified_index_value(month, area, code);
CREATE INDEX IF NOT EXISTS idx_unified_index_value_cov ON unified_index_value(month, area, code, value);
CREATE INDEX IF NOT EXISTS idx_unified_index_value_code ON unified_index_value(code);

CREATE TABLE IF NOT EXISTS unified_index_month (
  id TEXT PRIMARY KEY NOT NULL,
  month TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_unified_index_month ON unified_index_month(month);

-- A project's monomials, in order: each symbol with the indices it groups (JSON list of codes).
CREATE TABLE IF NOT EXISTS project_monomial (
  id TEXT PRIMARY KEY NOT NULL,
  project TEXT NOT NULL,
  position INTEGER NOT NULL,
  symbol TEXT NOT NULL,
  codes TEXT NOT NULL CHECK (json_valid(codes))
);
CREATE INDEX IF NOT EXISTS idx_project_monomial ON project_monomial(project, position);

-- 4c. CRONOGRAMA ------------------------------------------------------------
-- What the user set for a partida of the schedule; a partida with nothing set has no row.
CREATE TABLE IF NOT EXISTS project_task (
  id TEXT PRIMARY KEY NOT NULL,
  project TEXT NOT NULL,
  item TEXT NOT NULL,
  -- Working days typed by hand (0: a hito); NULL: metrado ÷ (rendimiento × incidencia).
  days INTEGER CHECK (days IS NULL OR (days >= 0 AND days <= 36500)),
  -- Incidencia: cuadrillas at work a day (0.3: a part of the day); NULL: one.
  crews REAL CHECK (crews IS NULL OR (crews >= 0.01 AND crews <= 99)),
  -- Predecesoras (JSON list of { from, kind: fs|ss|ff|sf, lag, calendar }).
  links TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(links)),
  -- «No comenzar antes de» ("2026-03-15").
  start TEXT,
  -- Avance real, 0 to 100 %.
  progress REAL CHECK (progress IS NULL OR (progress >= 0 AND progress <= 100))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_project_task ON project_task(project, item);
CREATE INDEX IF NOT EXISTS idx_project_task_item ON project_task(item);
CREATE INDEX IF NOT EXISTS idx_project_task_pinned ON project_task(project, id, start) WHERE start IS NOT NULL;

-- 4d. USERS AND PROJECT MEMBERS -------------------------------------------
-- App-level accounts: the database only stores them, Metra checks them (there are no engine
-- permissions any more). `role` is an owner (manages accounts and every project), an editor or
-- a viewer. Passwords are Argon2 hashes written by Rust.
CREATE TABLE IF NOT EXISTS bix_user (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  pass TEXT NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('owner', 'editor', 'viewer'))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_bix_user_name ON bix_user(name);

-- A project user: sees (and maybe edits) only the projects listed by name in `sees`/`edits`.
CREATE TABLE IF NOT EXISTS bix_member (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  pass TEXT NOT NULL,
  sees TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(sees)),
  edits TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(edits))
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_bix_member_name ON bix_member(name);

-- 5. AI MEMORY --------------------------------------------------------------
-- Each assistant's conversation per project (scope: budget, inputs, acu, measurements, specs).
CREATE TABLE IF NOT EXISTS ai_message (
  id TEXT PRIMARY KEY NOT NULL,
  project TEXT NOT NULL,
  scope TEXT NOT NULL,
  -- What the question was about, e.g. "2.1.1 Muro de soga".
  about TEXT NOT NULL,
  question TEXT NOT NULL,
  -- The answer with a summary of the changes it proposed.
  answer TEXT NOT NULL,
  outcome TEXT NOT NULL CHECK (outcome IN ('proposed', 'answered', 'applied', 'discarded', 'failed')),
  created TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
CREATE INDEX IF NOT EXISTS idx_ai_message_chat ON ai_message(project, scope, created);
