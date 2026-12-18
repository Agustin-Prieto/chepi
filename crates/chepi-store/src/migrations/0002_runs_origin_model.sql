-- 0002: the runs table carries the run's origin (chat | routine) and the
-- brain model pinned at run time (§7: timeline rows record their origin;
-- §9 S6: the runs API shows the model).

ALTER TABLE runs ADD COLUMN origin TEXT;
ALTER TABLE runs ADD COLUMN model TEXT;
