-- A shared candidate can have different display details at each source.
ALTER TABLE discovery_feed_items ADD COLUMN source_document TEXT
    CHECK (source_document IS NULL OR json_valid(source_document));
