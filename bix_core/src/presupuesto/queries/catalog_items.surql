-- Catalog partidas for what is typed, read on each (paused) keystroke instead of the whole
-- catalog: names that start with it (`idx_item_catalog` range on `key`), then names with a word
-- starting with each typed word (`idx_item_words`). Only when those find few, names with the
-- typed text inside a word (`idx_item_trigrams`: "creto" → "concreto"), the most relevant first
-- (BM25 favours short names: "Concreto" before "concreto f'c 210 …"). All bounded; Rust ranks
-- them (search::top) and drops the repeats, so the cost follows the matches, not the catalog.
LET $begins = (SELECT id, name, unit.name ?? "" AS unit FROM item WHERE key >= $key AND key < $upper LIMIT 40);
LET $words = (SELECT id, name, unit.name ?? "" AS unit FROM item WHERE name @@ $text LIMIT 160);
LET $inside = IF $grams != "" AND array::len($begins) + array::len($words) < $few {
  (SELECT id, name, unit FROM (
    SELECT id, name, unit.name ?? "" AS unit, search::score(1) AS score FROM item WHERE key @1@ $grams ORDER BY score DESC LIMIT 160
  ))
} ELSE { [] };
RETURN array::concat($begins, $words, $inside);
