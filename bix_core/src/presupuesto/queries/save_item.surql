-- Saves a partida or title: this part decides and parks a row that moves; close_gap.surql and
-- place_item.surql follow it (BudgetRepository::prepare). Codes never leave a gap: a typed code
-- goes at most one past the last of its title, a row that moves closes the place it left, and
-- one put where another is pushes that one and the ones after it one place down.
-- Subpartidas are saved by save_subitem.surql: a code here would bring one into the sheet.
IF $id != NONE AND $id.kind = "subitem" {
  THROW "rule:subitem_has_code";
};
IF $id != NONE AND $id.project != $project {
  THROW "rule:item_other_project";
};
-- Every value a WHERE below reads is a request parameter or a top-level LET: a block is planned
-- whole before it runs, so a WHERE on a LET of its own block reads the whole table
-- (query_lint.rs). The blocks only decide and write.

-- A typed code also picks the container: the title whose code is its prefix (02.03 for 02.03.01).
LET $parts = IF $code = NONE { [] } ELSE { string::split($code, ".") };
LET $parent_code = IF array::len($parts) > 1 { array::join(array::slice($parts, 0, -1), ".") } ELSE { NONE };
LET $parent_found = IF $parent_code = NONE {
  NONE
} ELSE {
  (SELECT VALUE id FROM project_item WHERE project = $project AND code = $parent_code AND kind = "title" LIMIT 1)[0]
};
IF $parent_code != NONE AND $parent_found = NONE {
  THROW string::concat("rule:no_parent_title|", $parent_code, "|", $code);
};
LET $target = IF $code = NONE { $parent_item } ELSE { $parent_found };
IF $id = NONE AND $target != NONE AND ($target.project != $project OR $target.kind != "title") {
  THROW "rule:pick_parent_title";
};
-- A new code for a row that has one moves it, with what it holds: first it parks at 00 (no row
-- has it: codes start at 01), then the gap it left closes.
LET $old = $id.code;
LET $old_end = string::concat($old ?? "", "/");
LET $moving = $id != NONE AND $code != NONE AND $code != $old;
IF $moving AND string::starts_with($code, string::concat($old, ".")) {
  THROW "rule:title_inside_itself";
};
IF $moving {
  UPDATE project_item SET code = string::concat("00", string::slice(code, string::len($old)))
  WHERE project = $project AND code >= $old AND code < $old_end;
};
LET $gap = IF $moving { $old } ELSE { NONE };
