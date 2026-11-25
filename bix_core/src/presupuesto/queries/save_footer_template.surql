-- The project's pie as a template for every project of this database: a new one, or the one
-- with that name replaced (how a template is changed: applied, edited, saved again).
LET $lines = SELECT position, alias, name, method, value, formula, highlight, iu
  FROM project_footer WHERE project = $project ORDER BY position;
IF array::len($lines) = 0 {
  THROW "rule:footer_has_no_lines";
};
LET $found = (SELECT VALUE id FROM footer_template WHERE name = $name LIMIT 1)[0];
IF $found != NONE {
  UPDATE $found SET lines = $lines;
} ELSE {
  CREATE footer_template SET name = $name, lines = $lines;
};
