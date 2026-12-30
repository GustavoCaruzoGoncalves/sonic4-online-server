-- Several games in progress in one account. What was there is slot 0, which is also the one that
-- launchers from before this migration use.
ALTER TABLE saves ADD COLUMN slot smallint NOT NULL DEFAULT 0 CHECK (slot BETWEEN 0 AND 4);
ALTER TABLE saves DROP CONSTRAINT saves_user_id_game_id_key;
ALTER TABLE saves ADD CONSTRAINT saves_user_id_game_id_slot_key UNIQUE (user_id, game_id, slot);
