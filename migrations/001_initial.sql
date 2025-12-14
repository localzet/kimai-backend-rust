-- Users table
CREATE TABLE IF NOT EXISTS users (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    mix_id VARCHAR(255) UNIQUE NOT NULL,
    email VARCHAR(255),
    created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    updated_at TIMESTAMP WITH TIME ZONE DEFAULT NOW()
);

-- User settings
CREATE TABLE IF NOT EXISTS user_settings (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kimai_api_url TEXT NOT NULL,
    kimai_api_key TEXT NOT NULL,
    rate_per_minute DOUBLE PRECISION DEFAULT 0,
    project_settings JSONB DEFAULT '{}',
    excluded_tags TEXT[] DEFAULT '{}',
    calendar_sync JSONB,
    user_preferences JSONB,
    created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    updated_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    UNIQUE(user_id)
);

-- Timesheets
CREATE TABLE IF NOT EXISTS timesheets (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kimai_id INTEGER NOT NULL,
    begin TIMESTAMP WITH TIME ZONE NOT NULL,
    "end" TIMESTAMP WITH TIME ZONE,
    duration INTEGER NOT NULL, -- minutes
    project_id INTEGER,
    project_name TEXT,
    activity_id INTEGER,
    activity_name TEXT,
    description TEXT,
    tags TEXT[] DEFAULT '{}',
    meta_fields JSONB,
    created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    updated_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    UNIQUE(user_id, kimai_id)
);

CREATE INDEX IF NOT EXISTS idx_timesheets_user_id ON timesheets(user_id);
CREATE INDEX IF NOT EXISTS idx_timesheets_begin ON timesheets(begin);
CREATE INDEX IF NOT EXISTS idx_timesheets_user_begin ON timesheets(user_id, begin);

-- Projects cache
CREATE TABLE IF NOT EXISTS projects (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kimai_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    data JSONB,
    created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    updated_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    UNIQUE(user_id, kimai_id)
);

-- Sync states
CREATE TABLE IF NOT EXISTS sync_states (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    last_kimai_sync TIMESTAMP WITH TIME ZONE,
    last_calendar_sync TIMESTAMP WITH TIME ZONE,
    last_ml_sync TIMESTAMP WITH TIME ZONE,
    sync_status VARCHAR(50) DEFAULT 'idle',
    error_message TEXT,
    created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    updated_at TIMESTAMP WITH TIME ZONE DEFAULT NOW(),
    UNIQUE(user_id)
);

-- ML history for learning from errors
CREATE TABLE IF NOT EXISTS ml_history (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    prediction_type VARCHAR(50) NOT NULL,
    input_data JSONB NOT NULL,
    output_data JSONB NOT NULL,
    actual_result JSONB,
    created_at TIMESTAMP WITH TIME ZONE DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_ml_history_user_id ON ml_history(user_id);
CREATE INDEX IF NOT EXISTS idx_ml_history_type ON ml_history(prediction_type);
CREATE INDEX IF NOT EXISTS idx_ml_history_created ON ml_history(created_at);

