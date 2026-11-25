IF $item.project != $project {
  THROW "rule:item_other_project";
};
IF $item.kind = "title" OR $source.kind = "title" {
  THROW "rule:title_no_acu";
};
IF $source = $item {
  THROW "rule:pick_other_item";
};
-- A copy of this project's own: inputs, prices and subpartidas (copy_into.surql, appended).
LET $copy_from = $source;
LET $copy_into = $item;
LET $copy_fresh = NONE;
