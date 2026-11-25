IF $id = NONE {
  CREATE steel_bar SET name = $name, diameter = $diameter, weight = $weight, hook = $hook, splice = $splice;
} ELSE {
  IF !record::exists($id) {
    THROW "rule:gone:bar";
  };
  UPDATE $id SET name = $name, diameter = $diameter, weight = $weight, hook = $hook, splice = $splice;
};
