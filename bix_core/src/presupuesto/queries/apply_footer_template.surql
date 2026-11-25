-- A template's lines copied into this project's pie (after its lines, or in their place with
-- `$replace`). The copy is the project's own: editing it changes neither the template nor
-- other projects. The template keeps each line's position, so their order and gaps carry over.
LET $lines = $template.lines;
IF $lines = NONE { THROW "rule:gone:template" };
IF $replace { DELETE project_footer WHERE project = $project; };
-- After the last line, a whole gap away, so a line can still go between them.
LET $start = ((SELECT VALUE position FROM project_footer WHERE project = $project ORDER BY position DESC LIMIT 1)[0] ?? -$gap) + $gap;
FOR $line IN $lines {
  CREATE project_footer SET project = $project, position = $start + $line.position, alias = $line.alias,
    name = $line.name, method = $line.method, value = $line.value, formula = $line.formula,
    highlight = $line.highlight, iu = $line.iu;
};
