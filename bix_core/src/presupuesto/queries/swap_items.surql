IF $first.project != $project OR $second.project != $project {
  THROW "rule:item_other_project";
};
IF $first.parent != $second.parent {
  THROW "rule:same_level";
};
LET $prefix = IF $first.parent = NONE { "" } ELSE { string::concat($first.parent.code, ".") };
IF !string::starts_with($temp, $prefix) OR string::len($temp) != string::len($prefix) + 2 {
  THROW "rule:temp_code";
};
LET $a = $first.code;
LET $b = $second.code;
-- Each step renames a row and everything inside it (one index range, see delete_item); the
-- free code avoids a clash in between. Three statements, not a FOR: inside a loop the bounds
-- leave the index range and every row of the project is read (525 against 26 ms).
UPDATE project_item SET code = string::concat($temp, string::slice(code, string::len($a)))
  WHERE project = $project AND code >= $a AND code < string::concat($a, "/");
UPDATE project_item SET code = string::concat($a, string::slice(code, string::len($b)))
  WHERE project = $project AND code >= $b AND code < string::concat($b, "/");
UPDATE project_item SET code = string::concat($b, string::slice(code, string::len($temp)))
  WHERE project = $project AND code >= $temp AND code < string::concat($temp, "/");
