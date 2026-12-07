-- Distinct feeds publish independently, but one feed has one active refresh.
DROP INDEX discovery_one_running;
CREATE UNIQUE INDEX discovery_one_running_per_feed ON discovery_jobs(feed_id)
    WHERE status='running';
