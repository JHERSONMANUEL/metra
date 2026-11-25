-- Pastes the parts asked ($acu, $takeoff, $specs) of $source, a partida of this project, over
-- $over, another one: each part replaces what it had. The ACU goes through copy_into.surql,
-- appended: yield, rows and subpartidas, as copying an analysis does (it skips a subpartida that
-- would make a cycle). A new row gets its copy from paste_read/paste_new.surql.
LET $paste_into = $over;
IF $source.project != $project OR $paste_into.project != $project {
  THROW "rule:item_other_project";
};
IF $source.kind != "item" OR $paste_into.kind != "item" {
  THROW "rule:title_no_acu";
};
IF $source = $paste_into {
  THROW "rule:pick_other_item";
};
-- The inputs its rows use, read first: the ones the paste leaves without a row leave the project
-- (release_inputs.surql, appended after the copy).
LET $freed = SELECT VALUE out FROM project_acu WHERE in = $paste_into;
-- Its own analysis leaves first: the copy only adds rows it lacks.
IF $acu {
  DELETE project_acu WHERE in = $paste_into;
  DELETE project_sub WHERE in = $paste_into;
};
-- The metrado as it is: rows of dimensions or of bars (a partida has one or the other).
IF $takeoff {
  UPDATE $paste_into SET quantities = $source.quantities, steel = $source.steel, total_quantity = $source.total_quantity;
};
IF $specs {
  UPDATE $paste_into SET specs = $source.specs;
};
LET $copy_from = IF $acu { $source } ELSE { NONE };
LET $copy_into = $paste_into;
