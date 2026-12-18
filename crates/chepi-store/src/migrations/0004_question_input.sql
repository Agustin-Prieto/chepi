-- 0004: a permission question carries its structured tool input (v1.5 §9):
-- the serialized `Input:` line the permission card renders and the state
-- API echoes back. NULL for questions asked without one.

ALTER TABLE questions ADD COLUMN input TEXT;
