-- Two lines of the pie de presupuesto trade places (the arrows of the summary).
IF $first.project != $project OR $second.project != $project {
  THROW "rule:gone:footer_lines";
};
LET $a = $first.position;
LET $b = $second.position;
UPDATE $first SET position = $b;
UPDATE $second SET position = $a;
