-- Add local authentication support: password hash and email index
ALTER TABLE users
  ADD COLUMN IF NOT EXISTS password_hash TEXT;

-- Ensure email uniqueness (case-insensitive) for local registration
CREATE UNIQUE INDEX IF NOT EXISTS idx_users_email_unique ON users(LOWER(email)) WHERE email IS NOT NULL;
