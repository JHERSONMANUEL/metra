-- Lines of the pie de presupuesto, only this project's; the view refuses one that the lines
-- left still use.
FOR $id IN $ids {
  IF $id.project = $project { DELETE $id; };
};
