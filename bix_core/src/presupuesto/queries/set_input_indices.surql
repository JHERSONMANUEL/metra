-- Each input's unified index, on its catalog entry: the input is the same material in every
-- project, so they all share it. By id, not by WHERE: nothing here leaves an index.
FOR $row IN $rows {
  IF $row.input.project != $project {
    THROW "rule:gone:input";
  };
  UPDATE $row.input.input SET iu = $row.index;
};
