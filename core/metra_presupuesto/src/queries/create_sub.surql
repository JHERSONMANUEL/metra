-- A subpartida of this project (no code, not in the sheet): empty, or as a copy of the analysis
-- of $source (a partida or subpartida of any project, or a catalog partida `item`, which
-- stands for its largest analysis in any project). Only the analysis travels: yield, rows with
-- their quantities and the subpartidas it uses; prices are this project's (copy_into.surql,
-- appended), and a subpartida has no metrado.
IF $source != NONE AND !record::exists($source) {
  THROW "rule:gone:item";
};
IF $source != NONE AND record::tb($source) = "project_item" AND $source.kind = "title" {
  THROW "rule:title_no_acu";
};
LET $from = IF $source != NONE AND record::tb($source) = "item" {
  (
    SELECT VALUE id FROM (
      SELECT id, array::len(->project_acu) + array::len(->project_sub) AS rows
      FROM project_item
      WHERE catalog = $source
    )
    WHERE rows > 0
    ORDER BY rows DESC
    LIMIT 1
  )[0]
} ELSE {
  $source
};
-- One name and unit, one subpartida: the one there is is used, not a second.
IF array::len(
  SELECT VALUE id FROM project_item
  WHERE key = string::lowercase(string::trim($name)) AND project = $project AND kind = "subitem" AND unit = $unit
  LIMIT 1
) > 0 {
  THROW "rule:subitem_exists";
};
LET $made = (
  CREATE ONLY project_item SET
    project = $project,
    kind = "subitem",
    item = $name,
    unit = $unit,
    productivity = 1,
    catalog = fn::catalog_item($name, $unit, $catalog_found)
).id;
LET $copy_from = $from;
LET $copy_into = $made;
LET $copy_fresh = $made;
