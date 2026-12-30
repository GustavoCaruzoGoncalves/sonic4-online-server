-- What the notification is about, so that a launcher can word it in the player's language.
-- title and body stay as the English text for clients that do not know the kind.
ALTER TABLE notifications ADD COLUMN subject text, ADD COLUMN detail text;
