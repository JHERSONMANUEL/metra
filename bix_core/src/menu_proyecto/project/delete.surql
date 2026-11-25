BEGIN TRANSACTION;
  -- Only what is the project's own leaves: the catalogs (partidas, inputs, units) are shared and
  -- cleaned from Catálogos or Optimizar BD.
  -- Every lookup goes through an index (name, project, ACU in): no table is read whole. Plain
  -- lists and one statement per table, not a FOR over the partidas: inside a loop a condition
  -- on the loop's variable leaves the index and reads the whole table once per row.
  LET $project_ids = SELECT VALUE id FROM projects WHERE name = $name;
  LET $items = SELECT VALUE id FROM project_item WHERE project IN $project_ids;
  DELETE project_sub WHERE project IN $project_ids;
  DELETE project_acu WHERE in IN $items;
  DELETE project_item WHERE project IN $project_ids;
  DELETE project_input WHERE project IN $project_ids;
  DELETE project_overhead WHERE project IN $project_ids;
  DELETE project_footer WHERE project IN $project_ids;
  DELETE project_monomial WHERE project IN $project_ids;
  DELETE project_task WHERE project IN $project_ids;
  DELETE ai_message WHERE project IN $project_ids;
  DELETE $project_ids RETURN BEFORE;
COMMIT TRANSACTION;
