-- A parent is a title of the same project, and its code prefixes the child's code
-- (01 -> 01.02). Codes only grow with depth, so cycles and self-references are impossible.
DEFINE EVENT OVERWRITE check_item_parent ON project_item
  WHEN $event = "CREATE" OR $before.parent != $after.parent
  THEN {
    IF $after.parent != NONE {
      LET $parent_item = SELECT project, code, kind FROM ONLY $after.parent;
      IF $parent_item = NONE
      OR $parent_item.project != $after.project {
        THROW "rule:parent_other_project";
      };
      IF $parent_item.kind != "title" {
        THROW "rule:only_titles_contain";
      };
      IF $after.code = NONE
      OR $parent_item.code = NONE
      OR !string::starts_with($after.code, string::concat($parent_item.code, ".")) {
        THROW "rule:code_must_start_with_parent";
      };
    };
  };

-- Titles only group; ACU rows belong to items, and join an item and an input of one project.
DEFINE EVENT OVERWRITE check_acu_item ON project_acu
  WHEN $event = "CREATE" OR $before.in != $after.in OR $before.out != $after.out
  THEN {
    IF $after.in.kind = "title" {
      THROW "rule:title_no_acu";
    };
    IF $after.in.project != $after.out.project {
      THROW "rule:acu_other_project";
    };
  };
