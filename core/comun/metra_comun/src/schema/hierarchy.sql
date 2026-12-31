-- A parent is a title of the same project, and its code prefixes the child's code
-- (01 -> 01.02). Codes only grow with depth, so cycles and self-references are impossible.
CREATE TRIGGER IF NOT EXISTS check_item_parent_insert AFTER INSERT ON project_item
WHEN NEW.parent IS NOT NULL
BEGIN
  SELECT RAISE(ABORT, 'rule:parent_other_project')
    WHERE NOT EXISTS (SELECT 1 FROM project_item p WHERE p.id = NEW.parent AND p.project = NEW.project);
  SELECT RAISE(ABORT, 'rule:only_titles_contain')
    WHERE EXISTS (SELECT 1 FROM project_item p WHERE p.id = NEW.parent AND p.kind <> 'title');
  SELECT RAISE(ABORT, 'rule:code_must_start_with_parent')
    WHERE NEW.code IS NULL
       OR NOT EXISTS (SELECT 1 FROM project_item p
                      WHERE p.id = NEW.parent AND p.code IS NOT NULL
                        AND substr(NEW.code, 1, length(p.code) + 1) = p.code || '.');
END;

CREATE TRIGGER IF NOT EXISTS check_item_parent_update AFTER UPDATE OF parent ON project_item
WHEN NEW.parent IS NOT NULL AND NEW.parent IS NOT OLD.parent
BEGIN
  SELECT RAISE(ABORT, 'rule:parent_other_project')
    WHERE NOT EXISTS (SELECT 1 FROM project_item p WHERE p.id = NEW.parent AND p.project = NEW.project);
  SELECT RAISE(ABORT, 'rule:only_titles_contain')
    WHERE EXISTS (SELECT 1 FROM project_item p WHERE p.id = NEW.parent AND p.kind <> 'title');
  SELECT RAISE(ABORT, 'rule:code_must_start_with_parent')
    WHERE NEW.code IS NULL
       OR NOT EXISTS (SELECT 1 FROM project_item p
                      WHERE p.id = NEW.parent AND p.code IS NOT NULL
                        AND substr(NEW.code, 1, length(p.code) + 1) = p.code || '.');
END;

-- The ACU row takes the project of its partida when it is left blank.
CREATE TRIGGER IF NOT EXISTS fill_acu_project AFTER INSERT ON project_acu
WHEN NEW.project IS NULL
BEGIN
  UPDATE project_acu SET project = (SELECT project FROM project_item WHERE id = NEW.src) WHERE id = NEW.id;
END;

-- Titles only group; ACU rows belong to items, and join an item and an input of one project.
CREATE TRIGGER IF NOT EXISTS check_acu_item_insert AFTER INSERT ON project_acu
BEGIN
  SELECT RAISE(ABORT, 'rule:title_no_acu')
    WHERE EXISTS (SELECT 1 FROM project_item i WHERE i.id = NEW.src AND i.kind = 'title');
  SELECT RAISE(ABORT, 'rule:acu_other_project')
    WHERE NOT EXISTS (
      SELECT 1 FROM project_item i JOIN project_input p ON p.id = NEW.dst
      WHERE i.id = NEW.src AND i.project = p.project
    );
END;

CREATE TRIGGER IF NOT EXISTS check_acu_item_update AFTER UPDATE OF src, dst ON project_acu
WHEN NEW.src IS NOT OLD.src OR NEW.dst IS NOT OLD.dst
BEGIN
  SELECT RAISE(ABORT, 'rule:title_no_acu')
    WHERE EXISTS (SELECT 1 FROM project_item i WHERE i.id = NEW.src AND i.kind = 'title');
  SELECT RAISE(ABORT, 'rule:acu_other_project')
    WHERE NOT EXISTS (
      SELECT 1 FROM project_item i JOIN project_input p ON p.id = NEW.dst
      WHERE i.id = NEW.src AND i.project = p.project
    );
END;
