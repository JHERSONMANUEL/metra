-- The project's gastos generales as a template for every project of this database: a new one,
-- or the one with that name replaced (how a template is changed: applied, edited, saved again).
LET $rows = SELECT section, position, kind, name, unit, quantity, months, share, price
  FROM project_overhead WHERE project = $project ORDER BY section, position;
IF array::len($rows) = 0 {
  THROW "rule:source_has_no_overheads";
};
LET $found = (SELECT VALUE id FROM overhead_template WHERE name = $name LIMIT 1)[0];
IF $found != NONE {
  UPDATE $found SET rows = $rows;
} ELSE {
  CREATE overhead_template SET name = $name, rows = $rows;
};
