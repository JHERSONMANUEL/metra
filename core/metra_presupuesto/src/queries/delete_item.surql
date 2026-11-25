IF $id.project != $project {
  THROW "rule:item_other_project";
};
-- A title takes its whole subtree with it; ACU rows go first. Codes inside 01.02 sort
-- between "01.02" and "01.02/" ("/" follows "."), so one index range finds them all.
LET $code = $id.code;
LET $ids = IF $code = NONE {
  [$id]
} ELSE {
  SELECT VALUE id FROM project_item
  WHERE project = $project AND code >= $code AND code < string::concat($code, "/")
};
-- A partida another one uses as a subpartida stays until that ACU row goes (idx_project_sub_out;
-- $ids is a plain list, so the index serves it).
-- array::complement, not a closure over $ids: one copies the whole list per call.
LET $caller = array::complement(SELECT VALUE in FROM project_sub WHERE out IN $ids, $ids)[0];
IF $caller != NONE {
  THROW string::concat("rule:used_as_sub|", $caller.item);
};
DELETE project_sub WHERE in IN $ids;
-- One statement over the plain list: `in = $item` inside a FOR leaves the index and reads the
-- whole table once per partida (980 partidas × 3 rows: 12 minutes).
-- The inputs those rows use, read first: the ones left without a row leave the project
-- (release_inputs.surql, appended).
LET $freed = array::distinct(SELECT VALUE out FROM project_acu WHERE in IN $ids);
DELETE project_acu WHERE in IN $ids;
-- What the schedule set for them (idx_project_task_item); links to them from other partidas
-- are left out when the schedule is computed and dropped when those are saved again.
DELETE project_task WHERE item IN $ids;
-- The catalog partidas they point to stay: the catalog is cleaned from Catálogos or Optimizar BD.
DELETE $ids;
-- Its later siblings move up into its place (close_gap.surql, appended).
LET $gap = $code;
