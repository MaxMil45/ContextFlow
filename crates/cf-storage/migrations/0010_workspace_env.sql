-- Per-workspace environment variables (JSON). Local only: never exported,
-- scrubbed from user backups, and never logged.
ALTER TABLE contexts ADD COLUMN env_json TEXT;
