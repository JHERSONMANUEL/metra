IF $item.project != $project
OR $input.project != $project {
  THROW "rule:acu_other_project";
};
-- An input appears once per partida (idx_project_acu_pair): a clear message before the index's.
IF array::len(SELECT VALUE id FROM project_acu WHERE in = $item AND out = $input AND id != $id LIMIT 1) > 0 {
  THROW "rule:input_in_acu";
};
IF $id = NONE {
  RELATE $item -> project_acu -> $input SET
    quantity = $quantity,
    crew_size = $crew,
    waste = $waste;
} ELSE {
  IF $id.in != $item
  OR $id.out.project != $project {
    THROW "rule:acu_ownership";
  };
  UPDATE $id SET
    out = $input,
    quantity = $quantity,
    crew_size = $crew,
    waste = $waste;
};
