-- A unified index: new ($id none, known by its code) or renamed. Inputs and pie lines keep its
-- code, which never changes.
IF $id = NONE {
  IF record::exists(type::record("unified_index", $code)) {
    THROW "rule:catalog_taken";
  };
  CREATE type::record("unified_index", $code) SET code = $code, name = $name;
} ELSE {
  IF !record::exists($id) {
    THROW "rule:gone:index";
  };
  UPDATE $id SET name = $name;
};
