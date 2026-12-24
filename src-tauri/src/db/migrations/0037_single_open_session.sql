-- Only one task is tracked at a time. Of several open sessions the latest one stays; the
-- others are closed at their start, because the same time was counted in each of them.
UPDATE task_sessions SET ended_at = started_at
WHERE ended_at IS NULL AND rowid <> (
    SELECT rowid FROM task_sessions WHERE ended_at IS NULL
    ORDER BY started_at DESC, rowid DESC LIMIT 1
);
CREATE UNIQUE INDEX idx_task_sessions_single_open
    ON task_sessions((ended_at IS NULL)) WHERE ended_at IS NULL;
