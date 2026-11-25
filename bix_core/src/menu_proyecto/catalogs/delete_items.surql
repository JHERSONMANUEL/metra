-- Catalog partidas leave, those no partida of any project uses: a partida is deleted in its
-- budget, never from here. Returns how many left.
LET $free = array::complement($ids, SELECT VALUE catalog FROM project_item WHERE catalog IN $ids);
DELETE $free;
RETURN array::len($free);
