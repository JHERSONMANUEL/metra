-- A catalog input, new ($id none) or edited for every project that uses it: its name, unit and
-- type are one entry, so another entry with the same three is refused. Read at the top level,
-- where the key index serves it.
LET $taken = SELECT VALUE id FROM input WHERE key = string::lowercase($name) AND unit.name = string::lowercase(string::trim($unit)) AND input_type = $kind AND id != $id;
IF array::len($taken) > 0 {
  THROW "rule:catalog_taken";
};
LET $unit_id = fn::catalog_unit($unit, (SELECT VALUE id FROM unit WHERE name = string::lowercase(string::trim($unit ?? "")) LIMIT 1)[0]);
IF $id = NONE {
  CREATE input SET name = $name, unit = $unit_id, input_type = $kind, iu = $index;
} ELSE {
  IF !record::exists($id) {
    THROW "rule:gone:input";
  };
  UPDATE $id SET name = $name, unit = $unit_id, input_type = $kind, iu = $index;
};
