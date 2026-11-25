-- After save_item.surql and close_gap.surql: where the row lands, room for it, and the row.

-- Its code as typed; for a row that moved, the same place under its title as that title is
-- numbered now (the gap it left may have moved the title up: 03.02 is then 02.02).
LET $typed_last = IF $code = NONE { NONE } ELSE { array::last($parts) };
LET $final = IF !$moving { $code } ELSE IF $target = NONE { $typed_last } ELSE { string::concat($target.code, ".", $typed_last) };
-- The last code of the level it lands in, for a new row or one that moved (a parked row, 00,
-- sorts first and never is the last). Under a title its parent alone says the project: adding
-- `project =` made the planner intersect with the project's whole code index (17 ms against 1 ms
-- with 10 000 rows).
LET $placing = $code != NONE AND ($id = NONE OR $moving);
LET $level_last = IF $id != NONE AND !$moving {
  NONE
} ELSE IF $target = NONE {
  (SELECT VALUE code FROM project_item
    WHERE project = $project AND parent = NONE AND code != NONE ORDER BY code DESC LIMIT 1)[0]
} ELSE {
  (SELECT VALUE code FROM project_item WHERE parent = $target AND code != NONE ORDER BY code DESC LIMIT 1)[0]
};
LET $prefix = IF $target = NONE { "" } ELSE { string::concat($target.code, ".") };
LET $next = IF $level_last = NONE { 1 } ELSE { <int> array::last(string::split($level_last, ".")) + 1 };
LET $next_code = string::concat($prefix, IF $next < 10 { "0" } ELSE { "" }, <string> $next);
IF (($code = NONE AND $id = NONE) OR ($placing AND <int> $typed_last = $next)) AND $next > 99 {
  THROW "rule:level_full";
};
IF $placing AND (<int> $typed_last > $next OR <int> $typed_last < 1) {
  THROW string::concat("rule:code_gap|", $next_code);
};

-- Landing where a row is: that row and the ones after it move one place down, with all they
-- hold: one index range (that row, its later siblings and everything inside them, up to the end
-- of the title that holds them: "01.04" stops before "01/"; codes are digits and dots, so "a"
-- closes the first level), updated in one statement over its ids from the last one, so each row
-- takes a code already freed (a FOR, one statement a row: 300 ms for 1 000 rows). The digits at
-- `$shift_cut` grow by one, kept two wide (101 + n is 100 + the new number, read past its first
-- digit).
LET $taken = $placing AND array::len(SELECT VALUE id FROM project_item WHERE project = $project AND code = $final LIMIT 1) > 0;
IF $taken AND $next > 99 {
  THROW "rule:level_full";
};
LET $shift_cut = IF $taken { string::len($final) - 2 } ELSE { 0 };
LET $shift_end = IF !$taken {
  NONE
} ELSE IF $shift_cut = 0 {
  "a"
} ELSE {
  string::concat(string::slice($final, 0, $shift_cut - 1), "/")
};
LET $shifted = IF $taken {
  SELECT VALUE id FROM project_item WHERE project = $project AND code >= $final AND code < $shift_end ORDER BY code DESC
} ELSE {
  []
};
UPDATE $shifted SET code = string::concat(
  string::slice(code, 0, $shift_cut),
  string::slice(<string> (101 + <int> string::slice(code, $shift_cut, $shift_cut + 2)), 1),
  string::slice(code, $shift_cut + 2)
);

IF $id = NONE {
  -- A paste chooses the id (`$new_id`) so what it copies in can be read back by it.
  LET $created = $new_id ?? type::record("project_item", rand::uuid());
  CREATE $created SET
    project = $project,
    parent = $target,
    kind = $kind,
    code = $final ?? $next_code,
    item = $name,
    unit = $unit,
    productivity = $productivity,
    catalog = IF $kind = "title" { NONE } ELSE { fn::catalog_item($name, $unit, $catalog_found) };
} ELSE {
  -- The parked row lands with what it holds; the parent changes afterwards, once the codes
  -- already follow the new title.
  IF $moving {
    UPDATE project_item SET code = string::concat($final, string::slice(code, 2))
    WHERE project = $project AND code >= "00" AND code < "00/";
    IF $id.parent != $target {
      UPDATE $id SET parent = $target;
    };
  };
  LET $catalog = fn::catalog_of($id, $name, $unit, $catalog_found);
  UPDATE $id SET item = $name, unit = $unit, productivity = $productivity, catalog = $catalog;
};
