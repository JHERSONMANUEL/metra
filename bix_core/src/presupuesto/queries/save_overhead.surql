-- A line of the gastos generales: a new one at `$at` of its section (the first place after the
-- line before it; NONE puts it last), or `$id` with new values (it keeps its section and place).
-- Positions keep gaps (`$gap` apart): a new line takes the middle of the gap it lands in, so
-- nothing else is written. Only a gap used up moves the lines after it, and by a whole gap.
IF $id = NONE {
  LET $last = (SELECT VALUE position FROM project_overhead
    WHERE project = $project AND section = $section ORDER BY position DESC LIMIT 1)[0];
  LET $next = IF $at = NONE { NONE } ELSE {
    (SELECT VALUE position FROM project_overhead
      WHERE project = $project AND section = $section AND position >= $at ORDER BY position LIMIT 1)[0]
  };
  LET $place = IF $at = NONE { ($last ?? -$gap) + $gap }
    ELSE IF $next = NONE { $at - 1 + $gap }
    ELSE IF $next > $at { $at - 1 + ($next - $at + 1) / 2 }
    ELSE { $at };
  IF $at != NONE AND $next != NONE AND $next <= $at {
    UPDATE project_overhead SET position += $gap
      WHERE project = $project AND section = $section AND position >= $at;
  };
  CREATE project_overhead SET project = $project, section = $section, position = $place, kind = $kind,
    name = $name, unit = $unit, quantity = $quantity, months = $months, share = $share, price = $price;
} ELSE {
  IF $id.project != $project { THROW "rule:gone:overhead_row" };
  UPDATE $id SET name = $name, unit = $unit, quantity = $quantity, months = $months, share = $share, price = $price;
};
