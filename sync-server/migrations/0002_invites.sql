-- Optional invite-only sign-up (SIGNUPS = "invite", off by default): addresses
-- allowed to create an account. Existing accounts can always sign in. Add one with:
--   npx wrangler d1 execute massiveeq-sync --remote \
--     --command "INSERT INTO invites (email, created_at) VALUES ('someone@example.com', unixepoch() * 1000)"
CREATE TABLE invites (
  email TEXT PRIMARY KEY,
  created_at INTEGER NOT NULL
);

-- Housekeeping looks files up by age.
CREATE INDEX files_age ON files(created_at);
