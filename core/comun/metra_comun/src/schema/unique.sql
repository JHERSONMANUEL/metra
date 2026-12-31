-- One row per catalog entry, enforced by the database even when two clients write at once.
CREATE UNIQUE INDEX IF NOT EXISTS idx_unit_name ON unit(name);
CREATE UNIQUE INDEX IF NOT EXISTS idx_input_catalog ON input(key, unit, input_type);
-- A partida without a unit counts as one with an empty unit.
CREATE UNIQUE INDEX IF NOT EXISTS idx_item_catalog ON item(key, ifnull(unit, ''));
