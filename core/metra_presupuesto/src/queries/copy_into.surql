-- Copies into $copy_into the yield, ACU and subpartidas of $copy_from (nothing when $copy_from
-- is NONE). Appended by BudgetRepository::prepare after copy_acu.surql and add_sub.surql, which
-- set both. What fn::copy_acu needs is read here, in top-level statements, where the indexes
-- serve it: inside a function, or after a LET of the same block, a WHERE reads the whole table.

-- The subpartidas the source uses at any depth, and this project's partidas with their names
-- (read by the key index, the project filtered after). A subpartida just made for the copy
-- ($copy_fresh, set with $copy_into) is never a namesake: made from an analysis that uses one
-- of its name, it would use itself. An existing $copy_into is: using itself is a cycle.
LET $copy_reach = IF $copy_from = NONE { [] } ELSE { $copy_from.{..+collect}(->project_sub->project_item) };
LET $copy_keys = array::distinct($copy_reach.key);
LET $copy_namesakes = (SELECT id, key, unit, kind, project FROM project_item WHERE key IN $copy_keys)
  .filter(|$row| $row.project = $project AND $row.kind != "title" AND $row.id != $copy_fresh);
-- Decided before creating any: the subpartidas whose analysis travels.
LET $copy_missing = $copy_reach.filter(|$used| fn::partida_for($project, $used, $copy_namesakes) = NONE);
-- The inputs the copied rows use, as this project has them (same catalog input or name).
LET $copy_sources = IF $copy_from = NONE { [] } ELSE { array::concat([$copy_from], $copy_missing) };
LET $copy_rows = SELECT out.input AS input, out.input.key AS key, out.price AS price FROM $copy_sources->project_acu;
LET $copy_row_keys = $copy_rows.key;
LET $copy_named = SELECT VALUE id FROM input WHERE key IN $copy_row_keys;
LET $copy_have = (SELECT id, project, input, input.key AS key FROM project_input WHERE input IN $copy_named)
  .filter(|$row| $row.project = $project);
-- A name this project lacks becomes its own input, once, at the source's price.
LET $copy_lacking = $copy_rows.filter(|$row| $row.key NOT IN $copy_have.key);
LET $copy_new = array::distinct($copy_lacking.key).map(|$key| {
  id: type::record("project_input", rand::uuid()),
  row: $copy_lacking.find(|$row| $row.key = $key)
});
INSERT INTO project_input $copy_new.map(|$new| {
  id: $new.id,
  project: $project,
  input: $new.row.input,
  price: $new.row.price
});
IF $copy_from != NONE {
  fn::copy_acu($project, $copy_into, $copy_from, {
    missing: $copy_missing,
    namesakes: $copy_namesakes,
    inputs: array::concat(
      $copy_have.map(|$row| { id: $row.id, input: $row.input, key: $row.key }),
      $copy_new.map(|$new| { id: $new.id, input: $new.row.input, key: $new.row.key })
    )
  });
};
