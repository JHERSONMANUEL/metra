-- What was set for several partidas of $project at once (an assistant's proposal): each row
-- of $items is replaced by its one in $tasks, or goes when it has none.
-- Every partida and every one it waits for must be this project's (a deleted one is not).
FOR $item IN $items {
  IF $item.project != $project {
    THROW "rule:item_other_project";
  };
};
FOR $task IN $tasks {
  FOR $link IN $task.links {
    IF $link.from.project != $project {
      THROW "rule:item_other_project";
    };
  };
};
DELETE project_task WHERE project = $project AND item IN $items;
FOR $task IN $tasks {
  CREATE project_task SET project = $project, item = $task.item, days = $task.days, crews = $task.crews,
    links = $task.links, start = $task.start, progress = $task.progress;
};
