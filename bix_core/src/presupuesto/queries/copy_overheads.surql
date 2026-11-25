-- Another project's gastos generales copied into this one: after each section's last line (a
-- gap away), or in place of its lines with `$replace`. The rows keep their order and kinds;
-- the copy is this project's own, so changing it changes nothing else.
IF $from = $project { THROW "rule:copy_same_project" };
LET $rows = SELECT section, position, kind, name, unit, quantity, months, share, price
  FROM project_overhead WHERE project = $from ORDER BY section, position;
IF array::len($rows) = 0 { THROW "rule:source_has_no_overheads" };
IF $replace { DELETE project_overhead WHERE project = $project; };
LET $fixed = ((SELECT VALUE position FROM project_overhead WHERE project = $project AND section = 'fixed'
  ORDER BY position DESC LIMIT 1)[0] ?? -$gap) + $gap;
LET $variable = ((SELECT VALUE position FROM project_overhead WHERE project = $project AND section = 'variable'
  ORDER BY position DESC LIMIT 1)[0] ?? -$gap) + $gap;
FOR $row IN $rows {
  CREATE project_overhead SET project = $project, section = $row.section,
    position = (IF $row.section = 'fixed' { $fixed } ELSE { $variable }) + $row.position,
    kind = $row.kind, name = $row.name, unit = $row.unit, quantity = $row.quantity,
    months = $row.months, share = $row.share, price = $row.price;
};
