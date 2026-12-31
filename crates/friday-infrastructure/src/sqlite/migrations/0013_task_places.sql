-- Schema version 13. An order of the user's own on the work board
-- (docs/decisions/0037-dragging-and-an-order-of-ones-own.md).
ALTER TABLE tasks ADD COLUMN place INTEGER; -- within its status; NULL: by due date and priority
