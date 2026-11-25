IF $item.project != $project {
  THROW "rule:item_other_project";
};
IF $item.kind = "title" {
  THROW "rule:title_no_acu";
};
-- A catalog partida stands for its largest analysis in any project (none: start empty). Read
-- here, on the click, through the catalog index: nothing is read while the list is shown.
LET $from = IF $source != NONE AND record::tb($source) = "item" {
  (
    SELECT VALUE id FROM (
      SELECT id, array::len(->project_acu) + array::len(->project_sub) AS rows
      FROM project_item
      WHERE catalog = $source AND id != $item
    )
    WHERE rows > 0
    ORDER BY rows DESC
    LIMIT 1
  )[0]
} ELSE {
  $source
};
IF $from != NONE AND $from.kind = "title" {
  THROW "rule:title_no_acu";
};
-- The chosen partida, or this project's subpartida with that name and unit, or a new one: a
-- partida that exists only to be used inside others (no code, not in the sheet).
LET $found = IF $sub != NONE {
  IF $sub.project != $project {
    THROW "rule:sub_must_be_item";
  };
  IF $sub.kind = "title" {
    THROW "rule:title_as_sub";
  };
  $sub
} ELSE {
  (
    SELECT VALUE id FROM project_item
    WHERE key = string::lowercase(string::trim($name)) AND project = $project
      AND kind = "subitem" AND unit = $unit
    LIMIT 1
  )[0]
};
LET $target = IF $found != NONE {
  $found
} ELSE {
  (
    CREATE ONLY project_item SET
      project = $project,
      kind = "subitem",
      item = $name,
      unit = $unit,
      catalog = fn::catalog_item($name, $unit, $catalog_found)
  ).id
};
IF $target = $item {
  THROW "rule:self_sub";
};
-- No cycles: the partida must not be inside what the subpartida already uses, at any depth.
IF $target.{..+collect}(->project_sub->project_item) CONTAINS $item {
  THROW string::concat("rule:cycle|", $target.item);
};
IF array::len(SELECT VALUE id FROM project_sub WHERE in = $item AND out = $target LIMIT 1) > 0 {
  THROW "rule:sub_in_acu";
};
-- A new subpartida may start as a copy of a partida of any project (catalog suggestion): its
-- analysis becomes this project's own (copy_into.surql, appended); one this project had keeps
-- its own. add_sub_relate.surql follows.
LET $copy_from = IF $found = NONE { $from } ELSE { NONE };
LET $copy_into = $target;
LET $copy_fresh = IF $found = NONE { $target } ELSE { NONE };
