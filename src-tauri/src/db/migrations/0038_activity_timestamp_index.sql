-- A row is added every minute; without this each check read the whole table.
CREATE INDEX idx_activity_log_timestamp ON activity_log(timestamp);
