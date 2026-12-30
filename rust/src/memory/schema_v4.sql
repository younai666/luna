ALTER TABLE conversations ADD COLUMN observed_count INTEGER NOT NULL DEFAULT 0;

UPDATE conversations SET observed_count=retained_start;
