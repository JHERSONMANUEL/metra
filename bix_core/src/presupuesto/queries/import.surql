-- Planned by BudgetRepository::prepare_import (import.rs), which also joined the catalog: new
-- rows (titles before what they contain) and new catalog entries go in bulk inserts with the ids
-- and the codes chosen there (each after the last of its level: no holes); rows the project
-- already has get their name, unit and quantity.
-- The catalog entries the plan reuses must still be there (another session may have released
-- one since it was read): a SELECT over the plain list reads only those records.
IF array::len(SELECT VALUE id FROM $known) != array::len($known) {
  THROW "rule:catalog_changed_during_import";
};
-- The ACU rows of the rows that leave, by one statement over a plain list read at the top level
-- (inside a block, or a FOR, a WHERE on its own LET reads the whole table).
LET $leaving = IF $replace { SELECT VALUE id FROM project_item WHERE project = $project } ELSE { [] };
DELETE project_acu WHERE in IN $leaving;
IF $replace {
  -- Subpartidas go too: they only exist to be used inside the partidas that leave.
  DELETE project_sub WHERE project = $project;
  -- And the schedule set for them.
  DELETE project_task WHERE project = $project;
  DELETE project_item WHERE project = $project;
};
-- Names another session created meanwhile break the unique indexes: the import stops whole,
-- with the index's message, instead of linking rows to an entry that is not there.
INSERT INTO unit $new_units;
INSERT INTO item $new_items;
INSERT INTO project_item $creates;
FOR $row IN $updates {
  LET $id = $row.id;
  LET $catalog = IF $row.relink { $row.catalog } ELSE { $id.catalog };
  UPDATE $id SET item = $row.item, unit = $row.unit, catalog = $catalog;
  IF $row.quantities != NONE {
    UPDATE $id SET quantities = $row.quantities, total_quantity = $row.total;
  };
};
