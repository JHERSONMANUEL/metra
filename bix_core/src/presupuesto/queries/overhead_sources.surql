-- The other projects with gastos generales: their lines counted by project, then named.
LET $counts = SELECT project, count() AS lines FROM project_overhead WHERE project != $project GROUP BY project;
SELECT project, project.name AS name, lines FROM $counts WHERE project.name != NONE ORDER BY name;
