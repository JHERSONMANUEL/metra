-- Lines of the gastos generales (a heading with what it holds). Only this project's; the
-- positions left free are only gaps in the order.
FOR $id IN $ids {
  IF $id.project = $project { DELETE $id; };
};
