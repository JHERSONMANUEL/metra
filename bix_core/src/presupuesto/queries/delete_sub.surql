IF $id.project != $project {
  THROW "rule:sub_other_project";
};
-- The row leaves the ACU. A subpartida (never a partida of the sheet) that no other ACU uses
-- leaves the project with it: its own rows and the inputs only they used (release_inputs.surql,
-- appended). Its own subpartidas stay, shown unused on their page.
LET $sub = $id.out;
DELETE $id;
LET $orphan = IF $sub.kind = "subitem" AND array::len(SELECT VALUE id FROM project_sub WHERE out = $sub LIMIT 1) = 0 {
  [$sub]
} ELSE {
  []
};
DELETE project_sub WHERE in IN $orphan;
LET $freed = array::distinct(SELECT VALUE out FROM project_acu WHERE in IN $orphan);
DELETE project_acu WHERE in IN $orphan;
IF array::len($orphan) > 0 {
  DELETE $orphan;
};
