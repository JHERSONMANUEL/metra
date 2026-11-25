-- After add_sub.surql and copy_into.surql: the copy may have used this partida inside; refuse
-- the cycle it would close, then add the row.
IF $copy_from != NONE AND $target.{..+collect}(->project_sub->project_item) CONTAINS $item {
  THROW string::concat("rule:cycle|", $target.item);
};
RELATE $item -> project_sub -> $target SET
  project = $project,
  quantity = $quantity,
  waste = $waste;
