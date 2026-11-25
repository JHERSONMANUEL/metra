-- A catalog partida, new ($id none) or edited for every project that uses it. Its name and unit
-- are one entry; each partida keeps them as text too, and follows.
LET $taken = SELECT VALUE id FROM item WHERE key = string::lowercase($name) AND (unit.name ?? "") = string::lowercase(string::trim($unit ?? "")) AND id != $id;
IF array::len($taken) > 0 {
  THROW "rule:catalog_taken";
};
LET $unit_id = fn::catalog_unit($unit, (SELECT VALUE id FROM unit WHERE name = string::lowercase(string::trim($unit ?? "")) LIMIT 1)[0]);
IF $id = NONE {
  CREATE item SET name = $name, unit = $unit_id;
} ELSE {
  IF !record::exists($id) {
    THROW "rule:gone:item";
  };
  UPDATE $id SET name = $name, unit = $unit_id;
  UPDATE project_item SET item = $name, unit = $unit WHERE catalog = $id;
};
