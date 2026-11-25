IF $id.project != $project {
  THROW "rule:item_other_project";
};
UPDATE $id SET specs = $text;
