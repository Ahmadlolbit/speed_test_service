Feature: Results

  Scenario: A good result is taken and logged
    Given the setting SERVER_ID is "server-a"
    And the service runs
    When POST /api/results arrives with the body:
      """
      {"ping_ms":23.4,"download_mbps":48.21,"upload_mbps":11.07}
      """
    Then the answer is 204
    And the body is empty
    And the log has a line "result" at level INFO with:
      | field          | value       |
      | ping_ms        | 23.4        |
      | download_mbps  | 48.21       |
      | upload_mbps    | 11.07       |
      | test_id        | null        |
      | brand          | null        |
      | subscriber     | null        |
      | download_bytes | null        |
      | upload_bytes   | null        |
      | ip             | "127.0.0.1" |
      | server         | "server-a"  |

  Scenario: The address in the log line is the client's behind a trusted proxy
    Given the setting TRUSTED_PROXIES is "127.0.0.1"
    And the service runs
    When POST /api/results arrives with the header "X-Forwarded-For: 203.0.113.50" and the body:
      """
      {"ping_ms":1,"download_mbps":2,"upload_mbps":3}
      """
    Then the answer is 204
    And the log has a line "result" at level INFO with:
      | field | value          |
      | ip    | "203.0.113.50" |

  Scenario: Other keys are ignored and the content type is not checked
    Given the service runs
    When POST /api/results arrives with the header "Content-Type: text/plain" and the body:
      """
      {"ping_ms":0,"download_mbps":100000,"upload_mbps":0,"jitter_ms":4,"device":"phone"}
      """
    Then the answer is 204
    And the log does not say "jitter_ms"

  Scenario Outline: A bad result answers 422 and names the field
    Given the service runs
    When POST /api/results arrives with the body:
      """
      <body>
      """
    Then the answer is 422
    And the header Content-Type is "application/json"
    And the error code is "invalid_result"
    And the error message is "<message>"
    And the log has no line "result"

    Examples:
      | body                                                   | message                                |
      | {"download_mbps":1,"upload_mbps":1}                    | ping_ms is missing.                    |
      | {"ping_ms":1,"upload_mbps":1}                          | download_mbps is missing.              |
      | {"ping_ms":1,"download_mbps":1}                        | upload_mbps is missing.                |
      | {"ping_ms":"23","download_mbps":1,"upload_mbps":1}     | ping_ms must be a number.              |
      | {"ping_ms":1,"download_mbps":true,"upload_mbps":1}     | download_mbps must be a number.        |
      | {"ping_ms":-1,"download_mbps":1,"upload_mbps":1}       | ping_ms must be from 0 to 60000.       |
      | {"ping_ms":60001,"download_mbps":1,"upload_mbps":1}    | ping_ms must be from 0 to 60000.       |
      | {"ping_ms":1,"download_mbps":100000.5,"upload_mbps":1} | download_mbps must be from 0 to 100000. |
      | {"ping_ms":1,"download_mbps":1,"upload_mbps":-0.1}     | upload_mbps must be from 0 to 100000.  |
      | {"ping_ms":1,                                          | The body is not a JSON object.         |
      | [1,2,3]                                                | The body is not a JSON object.         |

  Scenario: An empty body answers 422
    Given the service runs
    When POST /api/results arrives
    Then the answer is 422
    And the error message is "The body is not a JSON object."

  Scenario: A body over 4 KiB answers 413
    Given the service runs
    When POST /api/results arrives with a good result padded to 4097 bytes
    Then the answer is 413
    And the error code is "too_large"
    And the error message is "The body is over 4 KiB."
    And the log has no line "result"

  Scenario: A Content-Length over 4 KiB answers 413 before the body is read
    Given the service runs
    When a connection sends "POST /api/results HTTP/1.1\r\nHost: speedtest.example.com\r\nContent-Length: 4097\r\n\r\n"
    Then the connection gets an answer with status 413
    And the answer on the connection has the line "Connection: close"
    And the connection is closed within 2 seconds
    And the log has no line "result"

  Scenario: A body that does not arrive within 10 seconds answers 408 and the connection is closed
    Given the service runs
    When a connection sends "POST /api/results HTTP/1.1\r\nHost: speedtest.example.com\r\nContent-Length: 60\r\n\r\n{"
    Then the connection is still open after 9 seconds
    And the connection gets an answer with status 408
    And the answer on the connection has the line "Connection: close"
    And the error code on the connection is "stalled"
    And the connection is closed within 2 seconds
    And the log has no line "result"

  Scenario: A body of exactly 4 KiB is taken
    Given the service runs
    When POST /api/results arrives with a good result padded to 4096 bytes
    Then the answer is 204

  Scenario: Another method on `/api/results` answers 405
    Given the service runs
    When GET /api/results arrives
    Then the answer is 405
    And the header Allow is "POST"

  Scenario: Without DATABASE_URL the service starts and stores nothing
    Given the service runs
    Then the log has a line "results are not stored: DATABASE_URL is not set" at level INFO
    When POST /api/results arrives with the body:
      """
      {"ping_ms":1,"download_mbps":2,"upload_mbps":3}
      """
    Then the answer is 204

  Scenario: The start stops when the database cannot be reached
    Given DATABASE_URL points at a closed port with the password "made-up-secret"
    When the service starts
    Then it stops
    And it ends with exit code 1
    And the log has a line "exiting" at level ERROR
    And the log says "the database cannot be reached"
    And the log does not show the database address or its password

  Scenario: migrate gives up on a database that never answers
    When migrate runs against an address that never answers
    Then it ends with exit code 1
    And it took from 9 to 13 seconds
    And the log says "gave up after 10 seconds"

  Scenario: migrate needs DATABASE_URL
    When migrate runs
    Then it ends with exit code 1
    And the log says "DATABASE_URL: must be set to migrate"

  Scenario: migrate stops when the database cannot be reached
    Given DATABASE_URL points at a closed port with the password "made-up-secret"
    When migrate runs
    Then it ends with exit code 1
    And the log says "the database cannot be reached"
    And the log does not show the database address or its password
