-- Pasting a new row, last part: $new_id (made by place_item.surql) takes the parts asked of
-- $source ($acu: yield and analysis, $takeoff: metrado, $specs), and what $source holds
-- (paste_read.surql) comes under it in one insert: each row named `<$paste_key><suffix>`, so its
-- title and its analysis find it without a lookup (".02.01" hangs from ".02", ".02" from the new
-- row, `$paste_key` alone). Titles come before what they hold (by code).
IF $acu {
  UPDATE $new_id SET productivity = $source.productivity, hours_per_day = $source.hours_per_day;
};
IF $takeoff {
  UPDATE $new_id SET quantities = $source.quantities, steel = $source.steel, total_quantity = $source.total_quantity;
};
IF $specs {
  UPDATE $new_id SET specs = $source.specs;
};
LET $paste_code = $new_id.code;
INSERT INTO project_item $paste_rows.map(|$row| {
  id: type::record("project_item", string::concat($paste_key, $row.suffix)),
  project: $project,
  parent: type::record("project_item", string::concat($paste_key, string::slice($row.suffix, 0, string::len($row.suffix) - 3))),
  kind: $row.kind,
  code: string::concat($paste_code, $row.suffix),
  item: $row.item,
  unit: $row.unit,
  catalog: $row.catalog,
  productivity: IF $acu { $row.productivity } ELSE { 1 },
  hours_per_day: IF $acu { $row.hours_per_day } ELSE { NONE },
  quantities: IF $takeoff { $row.quantities } ELSE { [] },
  steel: IF $takeoff { $row.steel } ELSE { [] },
  total_quantity: IF $takeoff { $row.total_quantity } ELSE { 0 },
  specs: IF $specs { $row.specs } ELSE { NONE }
});
INSERT RELATION INTO project_acu $paste_acu.map(|$row| {
  in: type::record("project_item", string::concat($paste_key, $row.suffix)),
  out: $row.out,
  quantity: $row.quantity,
  crew_size: $row.crew_size,
  waste: $row.waste
});
INSERT RELATION INTO project_sub $paste_subs.map(|$row| {
  in: type::record("project_item", string::concat($paste_key, $row.suffix)),
  out: $row.out,
  project: $project,
  quantity: $row.quantity,
  waste: $row.waste
});
