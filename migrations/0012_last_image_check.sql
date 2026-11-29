ALTER TABLE agent ADD COLUMN last_image_check_at INTEGER;

UPDATE agent
SET last_image_check_at = (
    SELECT max(checked_at) FROM image_update WHERE agent_id = agent.id
)
WHERE id IN (SELECT agent_id FROM image_update);
