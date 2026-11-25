-- A line of the pie de presupuesto: a new one at `$at` (the first place after the line before
-- it; NONE puts it last), or `$id` with new values (it keeps its place). Positions keep gaps,
-- as in save_overhead.surql: a new line takes the middle of its gap and moves nothing else.
IF $id = NONE {
  LET $last = (SELECT VALUE position FROM project_footer WHERE project = $project ORDER BY position DESC LIMIT 1)[0];
  LET $next = IF $at = NONE { NONE } ELSE {
    (SELECT VALUE position FROM project_footer WHERE project = $project AND position >= $at ORDER BY position LIMIT 1)[0]
  };
  LET $place = IF $at = NONE { ($last ?? -$gap) + $gap }
    ELSE IF $next = NONE { $at - 1 + $gap }
    ELSE IF $next > $at { $at - 1 + ($next - $at + 1) / 2 }
    ELSE { $at };
  IF $at != NONE AND $next != NONE AND $next <= $at {
    UPDATE project_footer SET position += $gap WHERE project = $project AND position >= $at;
  };
  CREATE project_footer SET project = $project, position = $place, alias = $alias, name = $name,
    method = $method, value = $value, formula = $formula, highlight = $highlight, iu = $index;
} ELSE {
  IF $id.project != $project { THROW "rule:gone:footer_line" };
  UPDATE $id SET alias = $alias, name = $name, method = $method, value = $value, formula = $formula, highlight = $highlight, iu = $index;
};
