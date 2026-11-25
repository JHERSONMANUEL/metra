-- An overhead template with a new name; the unique index refuses one already taken.
IF $template.id = NONE { THROW "rule:gone:template" };
UPDATE $template SET name = $name;
