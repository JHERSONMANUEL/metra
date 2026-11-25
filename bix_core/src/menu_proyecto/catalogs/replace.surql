-- Catalog entries replaced by others in every project of the database, in one transaction:
-- $joins: inputs joined into another ({ to, from }); $moves: inputs that only change unit
-- ({ id, unit }); $item_joins and $item_moves, the same for partidas; $units, units that leave for
-- $unit ($unit_name), whose name the partidas and gastos generales keep as text. Planned by
-- replace.rs; what is not replaced comes empty.
LET $join_from = array::flatten($joins.from);
LET $owns = SELECT id, project, input FROM project_input WHERE input IN $join_from;
LET $kept = SELECT id, project, input FROM project_input WHERE input IN $joins.to;
fn::join_inputs($joins, $owns, $kept);
-- An entry without an index takes the first one of those it absorbs: the polinómica keeps it.
FOR $join IN $joins {
  IF $join.to.iu = NONE {
    UPDATE $join.to SET iu = array::first($join.from.iu.filter(|$code| $code != NONE));
  };
};
DELETE $join_from;
FOR $move IN $moves {
  UPDATE $move.id SET unit = $move.unit;
};
-- Each partida of a project takes the name and unit of the entry it now is.
LET $item_from = array::flatten($item_joins.from);
LET $uses = SELECT id, catalog FROM project_item WHERE catalog IN $item_from;
FOR $join IN $item_joins {
  LET $to = SELECT name, unit.name AS unit FROM ONLY $join.to;
  UPDATE $uses.filter(|$use| $use.catalog IN $join.from).id SET catalog = $join.to, item = $to.name, unit = $to.unit;
};
DELETE $item_from;
FOR $move IN $item_moves {
  UPDATE $move.id SET unit = $move.unit;
};
LET $old_names = SELECT VALUE name FROM $units;
IF array::len($units) > 0 {
  -- Planned outside this transaction: an entry saved meanwhile in a leaving unit stops it.
  IF array::len(SELECT VALUE id FROM input WHERE unit IN $units) > 0 OR array::len(SELECT VALUE id FROM item WHERE unit IN $units) > 0 {
    THROW "rule:catalog_changed_during_replace";
  };
  -- Units are kept as text, without an index: a one-off clean-up reads the tables once.
  UPDATE project_item SET unit = $unit_name WHERE unit IN $old_names;
  UPDATE project_overhead SET unit = $unit_name WHERE unit IN $old_names;
  DELETE $units;
};
RETURN array::len($join_from) + array::len($item_from) + array::len($units);
