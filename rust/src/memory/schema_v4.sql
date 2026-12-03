ALTER TABLE conversations ADD COLUMN observed_count INTEGER NOT NULL DEFAULT 0;

-- The old Observer already processed the archived prefix. Leave the raw tail
-- available for incremental observation without replaying that prefix.
UPDATE conversations SET observed_count=retained_start;
