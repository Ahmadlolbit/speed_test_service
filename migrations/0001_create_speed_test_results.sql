CREATE TABLE IF NOT EXISTS speed_test_results (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    test_id uuid UNIQUE,
    brand text,
    subscriber text,
    ping_ms double precision NOT NULL,
    download_mbps double precision NOT NULL,
    upload_mbps double precision NOT NULL,
    download_bytes bigint,
    upload_bytes bigint,
    ip inet NOT NULL,
    user_agent text,
    server text NOT NULL,
    started_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS speed_test_results_created_at_index ON speed_test_results (created_at);
CREATE INDEX IF NOT EXISTS speed_test_results_subscriber_created_at_index ON speed_test_results (subscriber, created_at);
