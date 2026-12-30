UPDATE user_achievements SET evidence = 'client_reported' WHERE evidence = 'server_verified';
ALTER TABLE user_achievements DROP CONSTRAINT user_achievements_evidence_check;
ALTER TABLE user_achievements ADD CONSTRAINT user_achievements_evidence_check
    CHECK (evidence IN ('client_reported', 'save_corroborated'));
DROP TABLE leaderboard_entries;
DROP TABLE score_submissions;
DROP TABLE leaderboards;
