IF $id.project != $project {
  THROW "rule:item_other_project";
};
IF $id.kind = "title" {
  THROW "rule:title_no_measurements";
};
-- A partida is measured one way: by rows of dimensions or by its bars.
IF array::len($id.steel) > 0 {
  THROW "rule:measured_as_steel";
};
LET $stored_rows = $id.quantities.map(
  |$row| [$row.description, $row.times, $row.count, $row.length, $row.width, $row.height, $row.formula]
);
LET $expected_rows = $expected.map(
  |$row| [$row.description, $row.times, $row.count, $row.length, $row.width, $row.height, $row.formula]
);
IF $stored_rows != $expected_rows {
  THROW "rule:changed:measurements";
};
UPDATE $id SET quantities = $rows, total_quantity = $total;
