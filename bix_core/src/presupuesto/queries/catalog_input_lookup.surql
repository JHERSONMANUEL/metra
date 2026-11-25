-- The catalog entries fn::catalog_input picks from for $name and $unit (schema/catalog.surql),
-- read here at the top of the request so the indexes serve them: inside a function the same
-- WHERE reads the whole catalog. Prepended by BudgetRepository::prepare to the queries that name
-- an input.
LET $catalog_unit_name = string::lowercase(string::trim($unit ?? ""));
LET $catalog_key = string::lowercase(string::trim($name ?? ""));
LET $catalog_found = {
  unit: (SELECT VALUE id FROM unit WHERE name = $catalog_unit_name LIMIT 1)[0],
  inputs: SELECT id, unit, input_type FROM input WHERE key = $catalog_key
};
-- Every catalog input with this name (any unit or type): this project's input "with the same
-- name" is the one pointing to one of them, found by idx_proj_inp, not by reading `input.key`
-- of each of the project's inputs.
LET $catalog_named = $catalog_found.inputs.id;
