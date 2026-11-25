-- A subpartida: no code and no title, so nothing in the sheet moves.
IF $id = NONE {
  CREATE project_item SET
    project = $project,
    kind = "subitem",
    item = $name,
    unit = $unit,
    productivity = $productivity,
    catalog = fn::catalog_item($name, $unit, $catalog_found);
} ELSE {
  IF $id.project != $project {
    THROW "rule:item_other_project";
  };
  IF $id.kind != "subitem" {
    THROW "rule:not_a_subitem";
  };
  LET $catalog = fn::catalog_of($id, $name, $unit, $catalog_found);
  UPDATE $id SET item = $name, unit = $unit, productivity = $productivity, catalog = $catalog;
};
