-- Flows drawn as boxes and wires (JSON); NULL = still the old step list.
ALTER TABLE flows ADD COLUMN graph TEXT;
