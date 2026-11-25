-- Lines of one section of this project at new positions: a line, or a heading with what it
-- holds, moved past its neighbour. Each block keeps the positions it used, so nothing else moves.
LET $section = $places[0].id.section;
FOR $place IN $places {
  IF $place.id.project != $project OR $place.id.section != $section {
    THROW "rule:changed:overhead_rows";
  };
  UPDATE $place.id SET position = $place.position;
};
