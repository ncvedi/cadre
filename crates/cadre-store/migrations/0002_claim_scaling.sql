-- Critical-path ordering without counting dependents on every claim.
ALTER TABLE tasks ADD COLUMN dependents INT NOT NULL DEFAULT 0;

UPDATE tasks t SET dependents = d.n
FROM (SELECT depends_on, count(*) AS n FROM task_deps GROUP BY depends_on) d
WHERE d.depends_on = t.id;

DROP INDEX IF EXISTS tasks_claim_idx;
CREATE INDEX tasks_claim_idx ON tasks (state, kind, (priority + dependents) DESC, created_at)
    WHERE owner_agent IS NULL;

-- Keep the count current whenever a dependency is added or removed.
CREATE FUNCTION cadre_task_deps_count() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        UPDATE tasks SET dependents = dependents + 1 WHERE id = NEW.depends_on;
    ELSIF TG_OP = 'DELETE' THEN
        UPDATE tasks SET dependents = dependents - 1 WHERE id = OLD.depends_on;
    END IF;
    RETURN NULL;
END
$$ LANGUAGE plpgsql;

CREATE TRIGGER task_deps_count AFTER INSERT OR DELETE ON task_deps
    FOR EACH ROW EXECUTE FUNCTION cadre_task_deps_count();
