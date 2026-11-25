-- Pasting a new row, first part (BudgetRepository::prepare): what is copied, read before anything
-- moves (placing the copy may push the source down, or land inside it). $source is a partida or a
-- title; a title brings all it holds. Each row keeps its code below the source as `suffix`
-- (".02.01"), which names its copy and its place under the new row (paste_new.surql).
-- Then catalog_item_lookup, save_item, close_gap and place_item make the new row, $new_id.
IF $source.project != $project OR $source.code = NONE {
  THROW "rule:item_other_project";
};
LET $paste_from = $source.code;
LET $paste_cut = string::len($paste_from);
LET $paste_end = string::concat($paste_from, "/");
-- What a title holds: one range of the code index ("02" up to "02/": "/" sorts right after ".").
LET $paste_rows = SELECT id, kind, item, unit, catalog, productivity, hours_per_day, quantities, steel, total_quantity, specs,
    string::slice(code, $paste_cut) AS suffix
  FROM project_item WHERE project = $project AND code > $paste_from AND code < $paste_end ORDER BY code;
LET $paste_ids = array::concat([$source], $paste_rows.id);
-- The analyses, through the edge index of each copied row: rows of inputs and of subpartidas.
LET $paste_acu = IF $acu {
  SELECT out, quantity, crew_size, waste, string::slice(in.code, $paste_cut) AS suffix FROM project_acu WHERE in IN $paste_ids
} ELSE {
  []
};
LET $paste_subs = IF $acu {
  SELECT out, quantity, waste, string::slice(in.code, $paste_cut) AS suffix FROM project_sub WHERE in IN $paste_ids
} ELSE {
  []
};
