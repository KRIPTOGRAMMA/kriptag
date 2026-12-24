-- Finished runs of recurring tasks. Completing a repeat moves its deadline and leaves
-- tasks.completed_at empty, so the work was not recorded anywhere.
CREATE TABLE task_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    completed_at TEXT NOT NULL
);
CREATE INDEX idx_task_runs_task_id ON task_runs(task_id);

-- Everything that was ever finished. Statistics read this, not tasks.completed_at.
CREATE VIEW task_finishes AS
    SELECT id AS task_id, title, category, project_id, completed_at
    FROM tasks WHERE completed_at IS NOT NULL
    UNION ALL
    SELECT t.id, t.title, t.category, t.project_id, r.completed_at
    FROM task_runs r JOIN tasks t ON t.id = r.task_id;
