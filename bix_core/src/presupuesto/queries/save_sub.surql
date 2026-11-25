IF $id.project != $project OR $id.in != $item {
  THROW "rule:sub_not_of_item";
};
UPDATE $id SET quantity = $quantity, waste = $waste;
