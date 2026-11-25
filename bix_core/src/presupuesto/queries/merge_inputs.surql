FOR $merge IN $merges {
  LET $keep = $merge.keep;
  LET $drop = $merge.drop;
  IF $keep.project != $project OR $drop.project != $project {
    THROW "rule:input_other_project";
  };
  -- A relation cannot change its target: each row moves to the kept input, and joins the row
  -- of a partida that already used both.
  -- Through the graph, not `WHERE out = $drop`: inside a FOR that reads the whole table.
  LET $rows = $drop<-project_acu;
  FOR $row IN (SELECT in, quantity, crew_size, waste FROM $rows) {
    fn::join_acu_row($row.in, $keep, $row.quantity, $row.crew_size, $row.waste);
  };
  DELETE $rows;
  DELETE $drop;
};
