IF $id.project != $project {
  THROW "rule:item_other_project";
};
IF $id.kind = "title" {
  THROW "rule:title_no_measurements";
};
-- A partida is measured one way: by rows of dimensions or by its bars.
IF array::len($id.quantities) > 0 {
  THROW "rule:measured_by_rows";
};
LET $stored_rows = $id.steel.map(|$row| [
  $row.description, $row.similar, $row.count, $row.bar, $row.weight, $row.length,
  $row.hooks, $row.hook_count, $row.hook_length, $row.splices, $row.splice_count, $row.splice_length
]);
LET $expected_rows = $expected.map(|$row| [
  $row.description, $row.similar, $row.count, $row.bar, $row.weight, $row.length,
  $row.hooks, $row.hook_count, $row.hook_length, $row.splices, $row.splice_count, $row.splice_length
]);
IF $stored_rows != $expected_rows {
  THROW "rule:changed:steel";
};
UPDATE $id SET steel = $rows, total_quantity = $total;
