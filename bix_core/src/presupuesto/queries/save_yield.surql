IF $id.project != $project {
  THROW "rule:item_other_project";
};
IF $id.kind = "title" {
  THROW "rule:title_no_yield";
};
UPDATE $id SET productivity = $productivity, hours_per_day = $hours;
