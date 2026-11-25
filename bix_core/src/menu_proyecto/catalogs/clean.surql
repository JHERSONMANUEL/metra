-- «Limpiar BD»: every catalog row nothing uses leaves, every list in this one transaction (all or
-- nothing). Each list is read after the ones before it left: an index or unit only a deleted
-- input had is unused too. Uses read at the top level, then compared (query_lint).
LET $inputs = array::complement((SELECT VALUE id FROM input), SELECT VALUE input FROM project_input);
DELETE $inputs;
LET $items = array::complement((SELECT VALUE id FROM item), SELECT VALUE catalog FROM project_item);
DELETE $items;
-- An index stays while an input, a pie line, a pie template or a saved monomial names it, or
-- while it has values (an imported table waits for its inputs).
LET $codes = array::flatten([
  (SELECT VALUE iu FROM input WHERE iu != NONE),
  (SELECT VALUE iu FROM project_footer WHERE iu != NONE),
  array::flatten(SELECT VALUE lines.iu FROM footer_template),
  array::flatten(SELECT VALUE codes FROM project_monomial)
]);
LET $valued = SELECT VALUE code FROM unified_index_value GROUP BY code;
LET $indices = SELECT VALUE id FROM unified_index WHERE code NOT IN $codes AND code NOT IN $valued;
DELETE $indices;
LET $units = array::complement((SELECT VALUE id FROM unit), array::concat(
  SELECT VALUE unit FROM input WHERE unit != NONE,
  SELECT VALUE unit FROM item WHERE unit != NONE
));
DELETE $units;
RETURN array::len($inputs) + array::len($items) + array::len($indices) + array::len($units);
