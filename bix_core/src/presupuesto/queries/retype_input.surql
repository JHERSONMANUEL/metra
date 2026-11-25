-- The old name stays in the catalog: it is only cleaned from Catálogos.
-- The type of an input of this project (labor, material, equipment…): every ACU row that uses
-- it follows, since they point to the project's input. As a rename, it points this project to
-- the catalog entry of that name, unit and type instead of changing it for every project.
IF $id.project != $project {
  THROW "rule:input_other_project";
};
IF $kind.position = NONE {
  THROW "rule:pick_input_type";
};
LET $old = $id.input;
LET $old_key = $old.key;
LET $old_unit = $old.unit;
LET $hit = (SELECT VALUE id FROM input WHERE key = $old_key AND unit = $old_unit AND input_type = $kind LIMIT 1)[0];
LET $new = IF $hit != NONE {
  $hit
} ELSE {
  (CREATE ONLY input SET name = $old.name, unit = $old_unit, input_type = $kind, iu = $old.iu).id
};
-- Another input of this project already is that entry: the same refusal a rename gives.
IF array::len(SELECT VALUE id FROM project_input WHERE project = $project AND id != $id AND input = $new) > 0 {
  THROW "rule:input_name_taken";
};
UPDATE $id SET input = $new;
