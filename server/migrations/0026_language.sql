-- The language each person's apps and pages speak ("en" or "sv"). NULL until
-- they choose, or until their first app or page says what its device speaks.
ALTER TABLE users ADD COLUMN lang TEXT;
