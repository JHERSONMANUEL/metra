-- Partidas with the same catalog entry as $item (same name and unit) in any project whose
-- analysis can be copied into it, largest first. Asked only while that partida's ACU is empty
-- and on screen: the catalog index finds its few uses (one per project at most, usually).
LET $catalog = $item.catalog;
IF $catalog = NONE {
  []
} ELSE {
  SELECT id AS source, project.name ?? "" AS project, rows FROM (
    SELECT id, project, array::len(->project_acu) + array::len(->project_sub) AS rows
    FROM project_item
    WHERE catalog = $catalog AND id != $item
  )
  WHERE rows > 0
  ORDER BY rows DESC
  LIMIT 3
};
