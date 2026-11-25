-- Inputs of this project that no ACU row uses any more leave it (its price with them). The
-- catalog names stay: they are cleaned from Catálogos or Optimizar BD. $freed: the project inputs whose rows
-- just left, read by the query this follows. All at the top level, so the indexes serve each
-- WHERE (idx_project_acu_out, idx_project_input_input).
LET $idle = array::complement($freed, SELECT VALUE out FROM project_acu WHERE out IN $freed);
IF array::len($idle) > 0 {
  DELETE $idle;
};

