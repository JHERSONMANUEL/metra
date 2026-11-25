-- Fixed input types. Ids are stable so code can tell labor and equipment (crew-based) apart.
UPSERT input_type:labor SET name = "Mano de obra", position = 1;
UPSERT input_type:material SET name = "Materiales", position = 2;
UPSERT input_type:equipment SET name = "Equipos", position = 3;
UPSERT input_type:subcontract SET name = "Subcontratos", position = 4;
UPSERT input_type:subitem SET name = "Subpartidas", position = 5;

-- The corrugated bars sold in Peru, with their nominal weight. Added once: an empty catalog
-- gets them, one already edited is left as it is. The hook is 12 diameters (the extension of a
-- standard 90° hook) and the splice 40 diameters, a usual starting value: each project's
-- drawings give the real ones, and both are edited in the catalog or in a row.
IF array::len(SELECT VALUE id FROM steel_bar LIMIT 1) = 0 {
  INSERT INTO steel_bar [
    { name: '6 mm', diameter: 6, weight: 0.222, hook: 0.07, splice: 0.24 },
    { name: '8 mm', diameter: 8, weight: 0.395, hook: 0.10, splice: 0.32 },
    { name: '3/8"', diameter: 9.5, weight: 0.560, hook: 0.11, splice: 0.38 },
    { name: '12 mm', diameter: 12, weight: 0.888, hook: 0.14, splice: 0.48 },
    { name: '1/2"', diameter: 12.7, weight: 0.994, hook: 0.15, splice: 0.51 },
    { name: '5/8"', diameter: 15.9, weight: 1.552, hook: 0.19, splice: 0.64 },
    { name: '3/4"', diameter: 19.1, weight: 2.235, hook: 0.23, splice: 0.76 },
    { name: '1"', diameter: 25.4, weight: 3.973, hook: 0.30, splice: 1.02 },
    { name: '1 3/8"', diameter: 35.8, weight: 7.907, hook: 0.43, splice: 1.43 }
  ];
};

-- SurrealDB plans a function body once, before its arguments are known: a WHERE on them never
-- reaches an index and reads the whole table on every call (EXPLAIN shows a TableScan; inside a
-- FOR, the loop's variable is the same). So these functions read nothing by WHERE: the query
-- that calls them looks the entries up at its top level, where the values are known and the
-- indexes serve them (budget/catalog_item_lookup.surql, budget/catalog_input_lookup.surql,
-- $found), and the functions only choose among them or create what is missing.

-- The catalog unit with this name ($found: the one the caller read by it), created the first time
-- it is used; none for a blank one.
DEFINE FUNCTION OVERWRITE fn::catalog_unit($name: option<string>, $found: option<record<unit>>) -> option<record<unit>> {
  LET $trimmed = string::trim($name ?? "");
  RETURN IF $trimmed = "" {
    NONE
  } ELSE IF $found != NONE {
    $found
  } ELSE {
    (CREATE ONLY unit SET name = $trimmed).id
  };
};

-- The catalog partida with this name and unit, created the first time any project uses it.
-- Projects share it; codes, quantities, ACU and costs stay in each project's project_item.
-- $found: { unit, items } read by catalog_item_lookup.surql for this name and unit.
DEFINE FUNCTION OVERWRITE fn::catalog_item($name: string, $unit: option<string>, $found: object) -> record<item> {
  LET $unit_id = fn::catalog_unit($unit, $found.unit);
  LET $hit = $found.items.find(|$item| $item.unit = $unit_id).id;
  RETURN IF $hit != NONE {
    $hit
  } ELSE {
    (CREATE ONLY item SET name = string::trim($name), unit = $unit_id).id
  };
};

-- A partida points to the catalog entry of its name and unit; a title to none. The queries that
-- create or rename rows set it (save_item, import), not an event: an event's condition would
-- read the row's fields on every code shift (a third of each UPDATE).

-- The catalog partida of row $id once it is named $name with $unit: the one it has while those
-- stay, the matching entry otherwise, none for a title. Read before the row's UPDATE.
DEFINE FUNCTION OVERWRITE fn::catalog_of($id: record<project_item>, $name: string, $unit: option<string>, $found: object) -> option<record<item>> {
  LET $row = SELECT kind, item, unit, catalog FROM ONLY $id;
  RETURN IF $row.kind = "title" {
    NONE
  } ELSE IF $row.catalog != NONE AND $row.item = $name AND $row.unit = $unit {
    $row.catalog
  } ELSE {
    fn::catalog_item($name, $unit, $found)
  };
};

-- The catalog input with this name, unit and type, created the first time any project uses it.
-- Projects share the name; the price stays in each project's project_input.
-- $found: { unit, inputs } read by catalog_input_lookup.surql for this name and unit.
DEFINE FUNCTION OVERWRITE fn::catalog_input($name: string, $unit: string, $kind: record<input_type>, $found: object) -> record<input> {
  LET $unit_id = fn::catalog_unit($unit, $found.unit);
  LET $hit = $found.inputs.find(|$input| $input.unit = $unit_id AND $input.input_type = $kind).id;
  IF $hit != NONE {
    RETURN $hit;
  };
  LET $made = (CREATE ONLY input SET name = string::trim($name), unit = $unit_id, input_type = $kind).id;
  -- A create that hands nothing back (the entry exists under a unit $found did not see) never
  -- leaves the caller with NONE: the entry is read by its unique index (idx_input_catalog).
  -- scan-ok: only when CREATE returned nothing, never on the usual path.
  RETURN $made ?? (SELECT VALUE id FROM input WHERE key = string::lowercase(string::trim($name)) AND unit = $unit_id AND input_type = $kind LIMIT 1)[0];
};

-- Catalog inputs joined into others, in every project (Optimizar BD, «Reemplazar»): $joins is
-- [{ to, from: [...] }]. In each project the copy of `to` stays (or the first copy of a `from`
-- becomes it, its price with it) and the ACU rows of the others join it as two rows of one
-- partida add up (fn::join_acu_row). $owns and $kept: the project inputs of the `from` and of the
-- `to`, as { id, project, input }, read by the caller at the top level (a WHERE here reads whole
-- tables: query_lint.rs). The caller deletes the `from` afterwards.
DEFINE FUNCTION OVERWRITE fn::join_inputs($joins: array<object>, $owns: array<object>, $kept: array<object>) {
  FOR $join IN $joins {
    LET $mine = $owns.filter(|$own| $own.input IN $join.from);
    LET $theirs = $kept.filter(|$own| $own.input = $join.to);
    FOR $project IN array::distinct($mine.project) {
      LET $here = $mine.filter(|$own| $own.project = $project).id;
      LET $found = $theirs.find(|$own| $own.project = $project).id;
      LET $keep = $found ?? $here[0];
      IF $found = NONE {
        UPDATE $keep SET input = $join.to;
      };
      FOR $drop IN $here {
        IF $drop != $keep {
          -- Through the graph: a relation cannot change its target, each row moves.
          LET $rows = $drop<-project_acu;
          FOR $row IN (SELECT in, quantity, crew_size, waste FROM $rows) {
            fn::join_acu_row($row.in, $keep, $row.quantity, $row.crew_size, $row.waste);
          };
          DELETE $rows;
          DELETE $drop;
        };
      };
    };
  };
};
