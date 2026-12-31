-- Fixed input types. Ids are stable so code can tell labor and equipment (crew-based) apart.
INSERT INTO input_type(id, name, position) VALUES ('input_type:labor', 'Mano de obra', 1)
  ON CONFLICT(id) DO UPDATE SET name = excluded.name, position = excluded.position;
INSERT INTO input_type(id, name, position) VALUES ('input_type:material', 'Materiales', 2)
  ON CONFLICT(id) DO UPDATE SET name = excluded.name, position = excluded.position;
INSERT INTO input_type(id, name, position) VALUES ('input_type:equipment', 'Equipos', 3)
  ON CONFLICT(id) DO UPDATE SET name = excluded.name, position = excluded.position;
INSERT INTO input_type(id, name, position) VALUES ('input_type:subcontract', 'Subcontratos', 4)
  ON CONFLICT(id) DO UPDATE SET name = excluded.name, position = excluded.position;
INSERT INTO input_type(id, name, position) VALUES ('input_type:subitem', 'Subpartidas', 5)
  ON CONFLICT(id) DO UPDATE SET name = excluded.name, position = excluded.position;

-- The corrugated bars sold in Peru, with their nominal weight. Added once: an empty catalog gets
-- them, one already edited is left as it is. The hook is 12 diameters (the extension of a standard
-- 90° hook) and the splice 40 diameters, a usual starting value.
INSERT INTO steel_bar(id, name, diameter, weight, hook, splice)
SELECT * FROM (
  SELECT 'steel_bar:6mm', '6 mm', 6.0, 0.222, 0.07, 0.24
  UNION ALL SELECT 'steel_bar:8mm', '8 mm', 8.0, 0.395, 0.10, 0.32
  UNION ALL SELECT 'steel_bar:3_8', '3/8"', 9.5, 0.560, 0.11, 0.38
  UNION ALL SELECT 'steel_bar:12mm', '12 mm', 12.0, 0.888, 0.14, 0.48
  UNION ALL SELECT 'steel_bar:1_2', '1/2"', 12.7, 0.994, 0.15, 0.51
  UNION ALL SELECT 'steel_bar:5_8', '5/8"', 15.9, 1.552, 0.19, 0.64
  UNION ALL SELECT 'steel_bar:3_4', '3/4"', 19.1, 2.235, 0.23, 0.76
  UNION ALL SELECT 'steel_bar:1', '1"', 25.4, 3.973, 0.30, 1.02
  UNION ALL SELECT 'steel_bar:1_3_8', '1 3/8"', 35.8, 7.907, 0.43, 1.43
) WHERE NOT EXISTS (SELECT 1 FROM steel_bar);
