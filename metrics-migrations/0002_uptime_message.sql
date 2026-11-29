ALTER TABLE probe_result ADD COLUMN message TEXT;
ALTER TABLE probe_result ADD COLUMN pending INTEGER NOT NULL DEFAULT false;
