-- Schema version 2. The model names conversations now. `named` says that a title was chosen,
-- by the model or the user, and isn't just the first question standing in for one.
ALTER TABLE conversations ADD COLUMN named INTEGER NOT NULL DEFAULT 0;

-- Until now a title was the first question (cut to 60 characters, ending in an ellipsis) or
-- the user's own. Whatever isn't clearly the question counts as the user's, and is kept.
UPDATE conversations SET named = 1
WHERE title IS NOT NULL
  AND NOT EXISTS (
    SELECT 1
    FROM messages m, json_each(m.content) block
    WHERE m.conversation_id = conversations.id
      AND m.seq = 0
      AND (
        trim(json_extract(block.value, '$.text')) = title
        OR (title LIKE '%…'
            AND substr(trim(json_extract(block.value, '$.text')), 1, length(title) - 1)
              = substr(title, 1, length(title) - 1))
      )
  );
