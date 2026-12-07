-- Retain release choices in saved drafts and recoverable publication intents.
UPDATE import_drafts
SET draft = json_remove(json_set(draft, '$.metadata.releases',
    CASE WHEN json_type(draft, '$.metadata.release') = 'object'
         THEN json_array(json_extract(draft, '$.metadata.release'))
         ELSE json_array() END), '$.metadata.release')
WHERE json_type(draft, '$.metadata.release') IS NOT NULL;

UPDATE download_jobs
SET target = json_remove(json_set(target, '$.review.releases',
    CASE WHEN json_type(target, '$.review.release') = 'object'
         THEN json_array(json_extract(target, '$.review.release'))
         ELSE json_array() END), '$.review.release')
WHERE json_type(target, '$.review.release') IS NOT NULL;
