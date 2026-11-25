-- A unit, new ($id none) or renamed: inputs and catalog partidas point to it, and the partidas
-- and gastos generales of every project keep its name as text, so they follow.
LET $taken = SELECT VALUE id FROM unit WHERE name = string::lowercase(string::trim($name)) AND id != $id;
IF array::len($taken) > 0 {
  THROW "rule:catalog_taken";
};
LET $items = SELECT VALUE id FROM item WHERE $id != NONE AND unit = $id;
LET $old = $id.name;
IF $id = NONE {
  CREATE unit SET name = $name;
} ELSE {
  IF !record::exists($id) {
    THROW "rule:gone:unit";
  };
  UPDATE $id SET name = $name;
  UPDATE project_item SET unit = $name WHERE catalog IN $items;
};
-- A rename reaches the gastos generales too (a new unit has no old name: nothing matches).
UPDATE project_overhead SET unit = $name WHERE $old != NONE AND unit = $old;
