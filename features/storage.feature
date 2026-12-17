@database @serial
Feature: Storage

  Scenario: migrate makes the table and can run again
    Given the service has a database of its own
    When migrate runs
    Then it ends with exit code 0
    And the log has a line "migrated" at level INFO with:
      | field   | value                |
      | table   | "speed_test_results" |
      | version | 1                    |
    When migrate runs
    Then it ends with exit code 0
    And the table speed_test_results holds 0 rows
    And the log does not show the database address or its password

  Scenario: A result is stored with what the server saw
    Given the setting SERVER_ID is "server-a"
    And the service has a database of its own
    And the database is migrated
    And the service runs
    When a good result arrives
    Then the answer is 204
    And the log has a line "result" at level INFO
    And the stored row has:
      | field          | value              |
      | ping_ms        | 23.4               |
      | download_mbps  | 48.21              |
      | upload_mbps    | 11.07              |
      | ip             | "127.0.0.1"        |
      | user_agent     | "SpeedTestApp/2.1" |
      | server         | "server-a"         |
      | test_id        | null               |
      | brand          | null               |
      | subscriber     | null               |
      | download_bytes | null               |
      | upload_bytes   | null               |
      | started_at     | null               |
      | created_at     | set                |
    And the log does not show the database address or its password

  Scenario: Results without a test id are all kept
    Given the service has a database of its own
    And the database is migrated
    And the service runs
    When a good result arrives
    And a good result arrives
    Then the answer is 204
    And the table speed_test_results holds 2 rows

  Scenario: A second result for the same test id is dropped by the database
    Given the service has a database of its own
    And the database is migrated
    When two results with the test id "6f1c2d3e-4b5a-4c7d-8e9f-0a1b2c3d4e5f" are stored
    Then the table speed_test_results holds 1 row

  Scenario: The start stops when the table is not made
    Given the service has a database of its own
    When the service starts
    Then it stops
    And it ends with exit code 1
    And the log has a line "exiting" at level ERROR
    And the log says "the table speed_test_results is not made: run migrate"
    And the log does not show the database address or its password

  Scenario: The start stops when the table is not at the newest version
    Given the service has a database of its own
    And the database is migrated
    And the database runs DELETE FROM _sqlx_migrations
    When the service starts
    Then it stops
    And it ends with exit code 1
    And the log says "the table speed_test_results is not at the newest version 1: run migrate"

  Scenario: The start stops when the table was dropped by hand
    Given the service has a database of its own
    And the database is migrated
    And the database runs DROP TABLE speed_test_results
    When the service starts
    Then it stops
    And it ends with exit code 1
    And the log says "the table speed_test_results is missing"

  Scenario: An older migrate leaves a database that a newer one migrated
    Given the service has a database of its own
    And the database is migrated
    And the database runs INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) VALUES (99, 'newer', true, '\x00', 0)
    When migrate runs
    Then it ends with exit code 0
    And the table speed_test_results holds 0 rows
    And the service still starts

  Scenario: Four migrate runs at the same moment wait for each other
    Given the service has a database of its own
    Then four migrate runs started at the same moment all end with exit code 0
    And the service still starts

  Scenario: A write that fails answers 503 and keeps the result in its error line
    Given the setting SERVER_ID is "server-a"
    And the service has a database of its own
    And the database is migrated
    And the service has a metrics port
    And the service runs
    And the database runs DROP TABLE speed_test_results
    When a good result arrives
    Then the answer is 503
    And the error code is "not_stored"
    And the error message is "The result was not stored."
    And the log has no line "result"
    And the log has a line "result not stored" at level ERROR with:
      | field         | value          |
      | ping_ms       | 23.4           |
      | download_mbps | 48.21          |
      | upload_mbps   | 11.07          |
      | test_id       | null           |
      | server        | "server-a"     |
    And the metrics show "speed_test_results_not_stored_total 1"
    And the metrics do not mention "speed_test_results_total{"
    And the log does not show the database address or its password

  Scenario: A write that hangs gives up after 3 seconds
    Given the service has a database of its own
    And the database is migrated
    And the service runs
    And the table speed_test_results is locked for 6 seconds
    When a good result arrives and is answered after 3 to 5 seconds
    Then the answer is 503
    And the error code is "not_stored"
    And the log has a line "result not stored" at level ERROR
    And the log says "gave up after 3 seconds"
    And after 5 seconds the table speed_test_results holds 0 rows

  Scenario: Results older than the retention are deleted at start
    Given the setting RESULTS_RETENTION_DAYS is "30"
    And the service has a database of its own
    And the database is migrated
    And the database runs INSERT INTO speed_test_results (ping_ms, download_mbps, upload_mbps, ip, server, created_at) VALUES (1, 2, 3, '203.0.113.77', 'server-a', now() - interval '31 days'), (1, 2, 3, '203.0.113.77', 'server-a', now() - interval '29 days'), (1, 2, 3, '2001:db8::7', 'server-a', now())
    And the service runs
    Then the log gets a line "old results deleted" at level INFO within 10 seconds
    And the log has a line "old results deleted" at level INFO with:
      | field           | value |
      | deleted         | 1     |
      | older_than_days | 30    |
    And the table speed_test_results holds 2 rows

  Scenario: Without a retention nothing is deleted
    Given the service has a database of its own
    And the database is migrated
    And the database runs INSERT INTO speed_test_results (ping_ms, download_mbps, upload_mbps, ip, server, created_at) VALUES (1, 2, 3, '203.0.113.77', 'server-a', now() - interval '400 days')
    And the service runs
    When a good result arrives
    Then the log has no line "old results deleted"
    And the table speed_test_results holds 2 rows

  Scenario: A retention that fails is one log line and the service keeps serving
    Given the setting RESULTS_RETENTION_DAYS is "30"
    And the service has a database of its own
    And the database is migrated
    And the database runs CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'refused'; END $$
    And the database runs CREATE TRIGGER refuse_delete BEFORE DELETE ON speed_test_results FOR EACH STATEMENT EXECUTE FUNCTION refuse()
    And the service runs
    Then the log gets a line "old results not deleted" at level ERROR within 10 seconds
    When GET /health arrives
    Then the answer is 200
    And the log does not show the database address or its password

  Scenario: Each batch of the retention keeps what it deleted when a run stops early
    Given the service has a database of its own
    And the database is migrated
    And the database holds 25 results older than 40 days
    And the newest 5 rows are locked for 12 seconds
    Then deleting results older than 30 days in batches of 10 within 5 seconds stops after deleting 20
    And the table speed_test_results holds 5 rows

  Scenario: One whole check with a dev token is stored with the server's own counts, once
    Given the setting DEV_TOKEN_URL is "https://speedtest.example.com"
    And the service has a database of its own
    And the database is migrated
    And the service runs
    When POST /api/dev/token arrives
    And the app keeps the token of the last answer
    And GET /api/info arrives with the same token
    And GET /health arrives
    And GET /download/test-1MB.bin arrives with the range "bytes=0-262143" and the same token
    And GET /download/test-5MB.bin arrives with the same token
    And POST /upload arrives with 65536 random bytes and the same token
    And POST /upload arrives with 1000 random bytes and the same token
    And a good result arrives with the same token
    Then the answer is 204
    And the stored row has:
      | field          | value   |
      | brand          | "dev"   |
      | subscriber     | "dev"   |
      | download_bytes | 5505024 |
      | upload_bytes   | 66536   |
      | started_at     | set     |
    And the stored row has the test id of the token
    When a good result arrives with the same token
    Then the answer is 204
    And the table speed_test_results holds 1 row
    And the log has 1 line "result"

  Scenario: A check with the token made by the backend's own code is stored with its brand and subscriber
    Given the service takes tokens signed by the backend's key
    And the service has a database of its own
    And the database is migrated
    And the service runs
    And the app holds the token made by the backend's own code
    When GET /download/test-1MB.bin arrives with the range "bytes=0-99" and the same token
    And a good result arrives with the same token
    Then the answer is 204
    And the stored row has:
      | field          | value                                  |
      | test_id        | "54a0e6a6-b9de-4cce-a2a2-91e3a1575e95" |
      | brand          | "brand-a"                              |
      | subscriber     | "000000000"                            |
      | download_bytes | 100                                    |
      | upload_bytes   | 0                                      |

  Scenario: A result that was not stored frees its check, and a later send is stored
    Given the service takes tokens signed by the test key
    And the service has a database of its own
    And the database is migrated
    And the service has a metrics port
    And the service runs
    And the app holds a token of the test key
    And the table speed_test_results is locked for 4 seconds
    When a good result arrives with the same token
    Then the answer is 503
    And the error code is "not_stored"
    And the log has no line "result"
    And the log has a line "result not stored" at level ERROR with:
      | field   | value       |
      | brand   | "brand-a"   |
      | ping_ms | 23.4        |
    And the "result not stored" line carries the test id of the token
    And after 2 seconds the table speed_test_results holds 0 rows
    When a good result arrives with the same token
    Then the answer is 204
    And the table speed_test_results holds 1 row
    And the stored row has the test id of the token
    And the log has 1 line "result"
    And the "result" line carries the test id of the token
    And the metrics show "speed_test_results_total{brand="brand-a"} 1"
    And the metrics show "speed_test_results_not_stored_total 1"
    And the metrics show "speed_test_result_ping_ms_count 1"

  Scenario: A result sent while another of the same check is still being written answers 503
    Given the service takes tokens signed by the test key
    And the service has a database of its own
    And the database is migrated
    And the service runs
    And the app holds a token of the test key
    And the table speed_test_results is locked for 4 seconds
    When a good result arrives with the same token, and another one 1 second later that is answered at once
    Then the first answers 503 and the second 503
    And the table speed_test_results holds 0 rows
    And the log has no line "result"
    And the log has 1 line "result not stored"
    And after 2 seconds the table speed_test_results holds 0 rows
    When a good result arrives with the same token
    Then the answer is 204
    And the table speed_test_results holds 1 row
    And the log has 1 line "result"

  Scenario: A result whose row is already there is kept without a line or a count
    Given the service takes tokens signed by the test key
    And the service has a database of its own
    And the database is migrated
    And the service has a metrics port
    And the service runs
    And the app holds a token of the test key
    And the table already holds a row with the test id of the token
    When a good result arrives with the same token
    Then the answer is 204
    And the table speed_test_results holds 1 row
    And the log has no line "result"
    And the log has no line "result not stored"
    When a good result arrives with the same token
    Then the answer is 204
    And the log has no line "result"
    And the metrics do not mention "speed_test_results_total{"
    And the metrics show "speed_test_results_not_stored_total 0"
