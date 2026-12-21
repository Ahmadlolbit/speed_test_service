Feature: One check

  Scenario: Downloads at the same moment never pass the check's limit together
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_DOWNLOAD_BYTES is "2621440"
    And the service runs
    And the app holds a token of the test key
    When 4 downloads of test-1MB.bin arrive at once with the same token
    Then 2 of them answer 200
    And 2 of them answer 429

  Scenario: Uploads at the same moment never pass the check's limit together
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_UPLOAD_BYTES is "2500"
    And the service runs
    And the app holds a token of the test key
    When 4 uploads of 1000 bytes arrive at once with the same token
    Then 2 of them answer 204
    And 2 of them answer 429

  Scenario: Past a limit the check answers 429 limit_reached without Retry-After
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_DOWNLOAD_BYTES is "1572864"
    And the service runs
    And the app holds a token of the test key
    When GET /download/test-1MB.bin arrives with the same token
    Then the answer is 200
    When GET /download/test-1MB.bin arrives with the same token
    Then the answer is 429
    And the header Content-Type is "application/json"
    And the error code is "limit_reached"
    And the answer has no header Retry-After
    When GET /download/test-1MB.bin arrives with the range "bytes=0-524287" and the same token
    Then the answer is 206
    When GET /download/test-1MB.bin arrives with the range "bytes=0-0" and the same token
    Then the answer is 429
    When GET /download/test-1MB.bin arrives with a token of the test key
    Then the answer is 200

  Scenario: A cut download gives back the bytes it did not send
    Given the service takes tokens signed by the test key
    And the setting DOWNLOAD_FILE_SIZES_MB is "1,100"
    And the setting CHECK_MAX_DOWNLOAD_BYTES is "105381888"
    And the service runs
    And the app holds a token of the test key
    When 1 connection with the same token asks for the range "bytes=0-104857599" of test-100MB.bin and reads nothing
    And GET /download/test-1MB.bin arrives with the same token
    Then the answer is 429
    When the held connections are closed
    Then the log has 1 call line for GET /download/test-100MB.bin with status 206
    When GET /download/test-1MB.bin arrives with the same token
    Then the answer is 200

  Scenario: The third transfer at once of a check with CHECK_MAX_TRANSFERS 2 answers 429
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_TRANSFERS is "2"
    And the service runs
    And the app holds a token of the test key
    When 2 connections with the same token ask for the range "bytes=0-1073741823" of test-1024MB.bin and read nothing
    And GET /download/test-1MB.bin arrives with the same token
    Then the answer is 429
    When POST /upload arrives with 1000 random bytes and the same token
    Then the answer is 429
    When GET /download/test-1MB.bin arrives with a token of the test key
    Then the answer is 200
    When GET /api/files arrives with the same token
    Then the answer is 200
    When the held connections are closed
    Then the log has 2 call lines for GET /download/test-1024MB.bin with status 206
    When GET /download/test-1MB.bin arrives with the same token
    Then the answer is 200

  Scenario: What is wrong with the call answers before the check, the check before the server
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_DOWNLOAD_BYTES is "1"
    And the setting CHECK_MAX_UPLOAD_BYTES is "1"
    And the setting UPLOAD_MAX_BYTES is "1000"
    And the service runs
    And the app holds a token of the test key
    When GET /download/test-1MB.bin arrives
    Then the answer is 401
    When GET /download/test-2MB.bin arrives with the same token
    Then the answer is 404
    When GET /download/test-1MB.bin arrives with the range "bytes=5000000-" and the same token
    Then the answer is 416
    When GET /download/test-1MB.bin arrives with the same token
    Then the answer is 429
    When HEAD /download/test-1MB.bin arrives with the same token
    Then the answer is 200
    When POST /upload arrives with 2000 random bytes and the same token
    Then the answer is 413
    When POST /upload arrives with 500 random bytes and the same token
    Then the answer is 429

  Scenario: A call refused by its check takes no place on the server
    Given the service takes tokens signed by the test key
    And the setting MAX_TRANSFERS is "1"
    And the setting CHECK_MAX_TRANSFERS is "1"
    And the service runs
    And the app holds a token of the test key
    When 1 connection with the same token asks for the range "bytes=0-1073741823" of test-1024MB.bin and reads nothing
    And GET /download/test-1MB.bin arrives with the same token
    Then the answer is 429
    When GET /download/test-1MB.bin arrives with a token of the test key
    Then the answer is 503
    When the held connections are closed
    Then the log has 1 call line for GET /download/test-1024MB.bin with status 206
    When GET /download/test-1MB.bin arrives with a token of the test key
    Then the answer is 200

  Scenario: An upload without a length is cut with 429 when it passes the check's limit
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_UPLOAD_BYTES is "100000"
    And the service runs
    And the app holds a token of the test key
    When a connection with the same token sends a chunked upload of 1048576 bytes
    Then the connection gets an answer with status 429
    And the answer on the connection has the line "Connection: close"
    And the error code on the connection is "limit_reached"
    And the connection is closed within 2 seconds

  Scenario: A limit of 0 is no limit
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_DOWNLOAD_BYTES is "0"
    And the setting CHECK_MAX_UPLOAD_BYTES is "0"
    And the setting CHECK_MAX_TRANSFERS is "0"
    And the setting DOWNLOAD_FILE_SIZES_MB is "1"
    And the service runs
    And the app holds a token of the test key
    When 12 downloads of test-1MB.bin arrive at once with the same token
    Then 12 of them answer 200
    When 12 uploads of 1000 bytes arrive at once with the same token
    Then 12 of them answer 204

  Scenario: The calls of an open server are never limited
    Given the setting CHECK_MAX_DOWNLOAD_BYTES is "1"
    And the setting CHECK_MAX_UPLOAD_BYTES is "1"
    And the setting CHECK_MAX_TRANSFERS is "1"
    And the service runs
    When GET /download/test-1MB.bin arrives
    Then the answer is 200
    When GET /download/test-1MB.bin arrives
    Then the answer is 200
    When POST /upload arrives with 1000 random bytes
    Then the answer is 204
    And no call line carries a test id

  Scenario: The calls of the shared login are never limited
    Given the service takes tokens signed by the test key
    And the setting CHECK_MAX_DOWNLOAD_BYTES is "1"
    And the service runs with the username "user" and the password "pass"
    When GET /download/test-1MB.bin arrives with the username "user" and the password "pass"
    Then the answer is 200
    When GET /download/test-1MB.bin arrives with the username "user" and the password "pass"
    Then the answer is 200
    And no call line carries a test id
    When GET /download/test-1MB.bin arrives with a token of the test key
    Then the answer is 429

  Scenario: The call line of a call with a token carries its test id
    Given the service takes tokens signed by the test key
    And the service runs
    And the app holds a token of the test key
    When GET /api/files arrives with the same token
    Then the answer is 200
    And the log has 1 call line for GET /api/files with status 200
    And the call line for GET /api/files carries the test id of the token

  Scenario: The first result of a check is taken with the server's own counts, a second answers 204 and is dropped
    Given the service takes tokens signed by the test key
    And the service has a metrics port
    And the service runs
    And the app holds a token of the test key
    When GET /api/info arrives with the same token
    And GET /download/test-1MB.bin arrives with the range "bytes=0-262143" and the same token
    And GET /download/test-1MB.bin arrives with the same token
    And HEAD /download/test-1MB.bin arrives with the same token
    And POST /upload arrives with 1000 random bytes and the same token
    And POST /upload arrives with 24 random bytes and the same token
    And a good result arrives with the same token
    Then the answer is 204
    And the log has a line "result" at level INFO with:
      | field          | value       |
      | brand          | "brand-a"   |
      | subscriber     | "100200300" |
      | download_bytes | 1310720     |
      | upload_bytes   | 1024        |
    And the "result" line carries the test id of the token
    When a good result arrives with the same token
    Then the answer is 204
    And the body is empty
    And the log has 1 line "result"
    And the metrics show "speed_test_results_total{brand="brand-a"} 1"
    And the metrics show "speed_test_result_ping_ms_count 1"

  Scenario: Results of one check at the same moment are taken once
    Given the service takes tokens signed by the test key
    And the service runs
    And the app holds a token of the test key
    When 6 good results arrive at once with the same token
    Then 6 of them answer 204
    And the log has 1 line "result"

  Scenario: A bad result does not use up the check
    Given the service takes tokens signed by the test key
    And the service runs
    And the app holds a token of the test key
    When POST /api/results arrives with the body and the same token:
      """
      {"ping_ms":1,"download_mbps":2}
      """
    Then the answer is 422
    When a good result arrives with the same token
    Then the answer is 204
    And the log has 1 line "result"

  Scenario: Each check takes its own result
    Given the service takes tokens signed by the test key
    And the service runs
    And the app holds a token of the test key
    When a good result arrives with the same token
    Then the log has 1 line "result"
    Given the app holds a token of the test key
    When a good result arrives with the same token
    Then the answer is 204
    And the log has 2 lines "result"

  Scenario: Results without a token are taken every time
    Given the service runs
    When POST /api/results arrives with the body:
      """
      {"ping_ms":1,"download_mbps":2,"upload_mbps":3}
      """
    And POST /api/results arrives with the body:
      """
      {"ping_ms":1,"download_mbps":2,"upload_mbps":3}
      """
    Then the answer is 204
    And the log has 2 lines "result"
