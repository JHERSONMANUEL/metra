-- Where the project is: units, materials and practice change by region.
SELECT name, district ?? "" AS district, province ?? "" AS province, department ?? "" AS department
FROM ONLY $project;
-- The same partida in other projects (indexed key): how it was measured and analysed there.
-- Their prices are not read: each project keeps its own.
SELECT
  project.name AS project,
  unit ?? "" AS unit,
  type::float(productivity) AS productivity,
  quantities.map(|$q| {
    description: $q.description,
    times: type::float($q.times),
    count: type::float($q.count),
    length: IF $q.length = NONE OR $q.length = NULL { NONE } ELSE { type::float($q.length) },
    width: IF $q.width = NONE OR $q.width = NULL { NONE } ELSE { type::float($q.width) },
    height: IF $q.height = NONE OR $q.height = NULL { NONE } ELSE { type::float($q.height) }
  }) AS quantities,
  (
    SELECT
      out.input.name AS input,
      out.input.input_type.name AS kind,
      out.input.unit.name AS unit,
      type::float(quantity) AS quantity,
      type::float(crew_size) AS crew,
      type::float(waste ?? 0) AS waste
    FROM project_acu
    WHERE in = $parent.id
  ) AS acu
FROM project_item
WHERE key = $key AND project != $project AND kind = "item"
LIMIT 5;
