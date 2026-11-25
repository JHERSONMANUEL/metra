-- A template's gastos generales copied into this project (after each section's last line, or
-- in place of its lines with `$replace`). The copy is the project's own: editing it changes
-- neither the template nor other projects.
LET $rows = $template.rows;
IF $rows = NONE { THROW "rule:gone:template" };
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
