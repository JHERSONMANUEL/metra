-- Several inputs leave the project together, with every ACU row that uses them, in every
-- partida: all of it or nothing. One that is not of this project (or is gone) refuses them all.
-- The inputs, left without rows, and the catalog names no project uses leave in
-- release_inputs.surql (appended). $ids folds at the top level: idx_project_acu_out serves it.
LET $freed = array::distinct($ids);
IF array::len(SELECT VALUE id FROM $freed WHERE project = $project) != array::len($freed) {
  THROW "rule:input_other_project";
};
DELETE project_acu WHERE out IN $freed;
