-- Catalog inputs leave every project: each project's input and the ACU rows that use it go with
-- them. All read at the top level (idx_project_input_input, idx_project_acu_out).
LET $own = SELECT VALUE id FROM project_input WHERE input IN $ids;
DELETE project_acu WHERE out IN $own;
DELETE $own;
DELETE $ids;
RETURN array::len($ids);
