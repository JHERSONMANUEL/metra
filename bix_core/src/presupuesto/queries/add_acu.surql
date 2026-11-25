IF $item.project != $project {
  THROW "rule:item_other_project";
};
IF $item.kind = "title" {
  THROW "rule:title_no_acu";
};
-- The chosen input, or the one of this project with the same name: one name, one price.
LET $linked = IF $input != NONE {
  IF $input.project != $project {
    THROW "rule:input_other_project";
  };
  $input
} ELSE {
  (
    SELECT VALUE id
    FROM project_input
    WHERE
      project = $project
      AND input IN $catalog_named
    LIMIT 1
  )[0]
};
-- An input appears once per partida (idx_project_acu_pair): a clear message before the index's.
IF $linked != NONE AND array::len(SELECT VALUE id FROM project_acu WHERE in = $item AND out = $linked LIMIT 1) > 0 {
  THROW "rule:input_in_acu";
};
-- Otherwise a new input of this project, with the unit and price typed in the row.
LET $project_input = IF $linked != NONE {
  $linked
} ELSE {
  IF $kind.position = NONE {
    THROW "rule:pick_input_type";
  };
  -- The name comes from the shared catalog; the price is this project's own.
  (
    CREATE ONLY project_input SET
      project = $project,
      input = fn::catalog_input($name, $unit, $kind, $catalog_found),
      price = $price
  ).id
};
RELATE $item -> project_acu -> $project_input SET
  quantity = $quantity,
  crew_size = $crew,
  waste = $waste;
-- The unified index typed for it: the catalog input's, shared by every project.
IF $index != NONE {
  UPDATE $project_input.input SET iu = $index;
};
