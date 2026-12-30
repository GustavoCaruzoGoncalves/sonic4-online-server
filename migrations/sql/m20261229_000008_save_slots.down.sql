DELETE FROM saves WHERE slot <> 0;
ALTER TABLE saves DROP CONSTRAINT saves_user_id_game_id_slot_key;
ALTER TABLE saves DROP COLUMN slot;
ALTER TABLE saves ADD CONSTRAINT saves_user_id_game_id_key UNIQUE (user_id, game_id);
