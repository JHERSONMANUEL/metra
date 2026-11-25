-- The old name stays in the catalog: it is only cleaned from Catálogos.
IF $id.project != $project {
  THROW "rule:input_other_project";
};
LET $input = $id.input;
IF array::len(
  SELECT VALUE id
  FROM project_input
  WHERE
    project = $project
    AND id != $id
    AND input IN $catalog_named
) > 0 {
  THROW "rule:input_name_taken";
};
-- Other projects may use the same catalog input: renaming here points this project to the
-- catalog entry of the new name instead of renaming it for everyone.
UPDATE $id SET
  input = fn::catalog_input($name, $unit, $input.input_type, $catalog_found),
  price = $price;
-- A new name keeps the unified index the old one had, unless it has one already.
IF $id.input != $input AND $id.input.iu = NONE AND $input.iu != NONE {
  UPDATE $id.input SET iu = $input.iu;
};
