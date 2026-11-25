-- Units leave, those no catalog input or partida has. Returns how many left.
LET $free = array::complement($ids, array::concat(
  SELECT VALUE unit FROM input WHERE unit IN $ids,
  SELECT VALUE unit FROM item WHERE unit IN $ids
));
DELETE $free;
RETURN array::len($free);
