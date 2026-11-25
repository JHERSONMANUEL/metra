-- The catalog entries fn::catalog_item picks from for $name and $unit (schema/catalog.surql), read
-- here at the top of the request so the indexes serve them: inside a function the same WHERE
-- reads the whole catalog. Prepended by BudgetRepository::prepare to the queries that name a
-- partida.
LET $catalog_unit_name = string::lowercase(string::trim($unit ?? ""));
LET $catalog_key = string::lowercase(string::trim($name ?? ""));
LET $catalog_found = {
  unit: (SELECT VALUE id FROM unit WHERE name = $catalog_unit_name LIMIT 1)[0],
  items: SELECT id, unit FROM item WHERE key = $catalog_key
};
