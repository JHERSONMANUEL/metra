IF $kind.position = NONE {
  THROW "rule:pick_input_type";
};
IF array::len(
  SELECT VALUE id
  FROM project_input
  WHERE
    project = $project
    AND input IN $catalog_named
) > 0 {
  THROW "rule:input_exists";
};
-- The name comes from the shared catalog; the price is this project's own.
LET $created = CREATE ONLY project_input SET
  project = $project,
  input = fn::catalog_input($name, $unit, $kind, $catalog_found),
  price = $price;
-- Its unified index, when given; else the one the catalog input may have from other projects.
IF $index != NONE {
  UPDATE $created.input SET iu = $index;
};
