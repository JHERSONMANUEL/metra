IF $id.in.project != $project
OR $id.out.project != $project {
  THROW "rule:acu_ownership";
};
-- Its input leaves the project when this was its last row (release_inputs.surql, appended).
LET $freed = [$id.out];
DELETE $id;
