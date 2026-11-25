-- What was set for one partida of $project: its row is replaced, or goes when $task is NONE.
-- The partida and every one it waits for must be this project's.
IF $item.project != $project {
  THROW "rule:item_other_project";
};
IF $task != NONE {
  FOR $link IN $task.links {
    IF $link.from.project != $project {
      THROW "rule:item_other_project";
    };
  };
};
-- idx_project_task: one indexed lookup, whatever the size of the budget.
DELETE project_task WHERE project = $project AND item = $item;
IF $task != NONE {
  CREATE project_task SET project = $project, item = $item, days = $task.days, crews = $task.crews,
    links = $task.links, start = $task.start, progress = $task.progress;
};
