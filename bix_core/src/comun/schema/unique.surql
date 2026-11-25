-- One row per catalog entry, enforced by the database even when two clients write at once.
DEFINE INDEX IF NOT EXISTS idx_unit_name ON unit COLUMNS name UNIQUE;
DEFINE INDEX IF NOT EXISTS idx_input_catalog ON input COLUMNS key, unit, input_type UNIQUE;
DEFINE INDEX IF NOT EXISTS idx_item_catalog ON item COLUMNS key, unit UNIQUE;
-- An input appears once in each partida's ACU. Its first column also finds an item's rows
-- (EXPLAIN: `in = $item` and `in IN $ids` scan it): no index on `in` alone.
DEFINE INDEX IF NOT EXISTS idx_project_acu_pair ON project_acu COLUMNS in, out UNIQUE;
-- A subpartida appears once in each partida's ACU.
DEFINE INDEX IF NOT EXISTS idx_project_sub_pair ON project_sub COLUMNS in, out UNIQUE;
