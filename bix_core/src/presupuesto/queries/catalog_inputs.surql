-- Catalog input names for what is typed: as catalog_items.surql, by `idx_input_key`,
-- `idx_input_words` and, when those find few, `idx_input_trigrams`. No prices: each project
-- keeps its own.
LET $begins = (SELECT id, name, unit.name ?? "" AS unit, input_type AS type_id, input_type.name AS type_name, iu AS index
  FROM input WHERE key >= $key AND key < $upper AND input_type.position != NONE LIMIT 40);
LET $words = (SELECT id, name, unit.name ?? "" AS unit, input_type AS type_id, input_type.name AS type_name, iu AS index
  FROM input WHERE name @@ $text AND input_type.position != NONE LIMIT 160);
LET $inside = IF $grams != "" AND array::len($begins) + array::len($words) < $few {
  (SELECT id, name, unit, type_id, type_name, `index` FROM (
    SELECT id, name, unit.name ?? "" AS unit, input_type AS type_id, input_type.name AS type_name, iu AS index, search::score(1) AS score
    FROM input WHERE key @1@ $grams AND input_type.position != NONE ORDER BY score DESC LIMIT 160
  ))
} ELSE { [] };
RETURN array::concat($begins, $words, $inside);
