SELECT *
FROM projects
WHERE
  (
    $after = ""
    OR name > $after
  )
  AND (
    string::lowercase(name) CONTAINS $search
    OR string::lowercase(client ?? "") CONTAINS $search
  )
ORDER BY name ASC
LIMIT $limit;
