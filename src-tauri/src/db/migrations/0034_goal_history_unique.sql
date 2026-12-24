-- One row per project and period. A new row used to be added on every change, which is
-- every minute while a task is tracked, and the list of the last 50 showed only today.
DELETE FROM project_goal_history WHERE rowid NOT IN (
    SELECT rowid FROM (
        SELECT rowid, ROW_NUMBER() OVER (
            PARTITION BY project_id, period_key ORDER BY recorded_at DESC, rowid DESC
        ) AS n FROM project_goal_history
    ) WHERE n = 1
);

DROP INDEX IF EXISTS idx_goal_history_project_period;
CREATE UNIQUE INDEX idx_goal_history_project_period
    ON project_goal_history(project_id, period_key);
