IF $id.project != $project {
  THROW "rule:input_other_project";
};
IF array::len(
  (
    SELECT VALUE id
    FROM project_acu
    WHERE out = $id
  )
) > 0 {
  THROW "rule:input_in_use";
};
DELETE $id;
