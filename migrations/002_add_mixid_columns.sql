-- Add MIX ID token storage and token_version for session invalidation
ALTER TABLE users
  ADD COLUMN IF NOT EXISTS mix_access_token TEXT,
  ADD COLUMN IF NOT EXISTS mix_refresh_token TEXT,
  ADD COLUMN IF NOT EXISTS mix_token_expires_at TIMESTAMP WITH TIME ZONE,
  ADD COLUMN IF NOT EXISTS mix_token_last_checked_at TIMESTAMP WITH TIME ZONE,
  ADD COLUMN IF NOT EXISTS token_version INTEGER DEFAULT 0;

-- Optional index for token checks
CREATE INDEX IF NOT EXISTS idx_users_token_version ON users(token_version);
