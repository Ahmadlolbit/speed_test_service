Feature: Uploads

  Scenario: An empty upload answers 204
    Given the service runs
    When POST /upload arrives
    Then the answer is 204
    And the body is empty

  Scenario: The call line counts the bytes that arrived
    Given the service runs
    When POST /upload arrives with 300000 random bytes
    Then the answer is 204
    And the log has 1 call line for POST /upload with status 204
    And the call line for POST /upload says 300000 bytes

  Scenario: A length over UPLOAD_MAX_BYTES answers 413 before the body is read
    Given the setting UPLOAD_MAX_BYTES is "10"
    And the service runs
    When a connection sends "POST /upload HTTP/1.1\r\nHost: speedtest.example.com\r\nContent-Length: 100\r\n\r\n"
    Then the connection gets an answer with status 413
    And the answer on the connection has the line "Connection: close"
    And the body on the connection is the line "{"error":{"code":"too_large","message":"The body is over 10 bytes."}}"
    And the connection is closed within 2 seconds
    And the log has 1 call line for POST /upload with status 413
    And the call line for POST /upload says 0 bytes

  Scenario: A body that grows past UPLOAD_MAX_BYTES answers 413 and the connection is closed
    Given the setting UPLOAD_MAX_BYTES is "10"
    And the service runs
    When a connection sends "POST /upload HTTP/1.1\r\nHost: speedtest.example.com\r\nTransfer-Encoding: chunked\r\n\r\n6\r\n012345\r\n"
    And the connection sends "6\r\n012345\r\n"
    Then the connection gets an answer with status 413
    And the answer on the connection has the line "Connection: close"
    And the connection is closed within 2 seconds
    And the log has 1 call line for POST /upload with status 413

  Scenario: Another method on `/upload` answers 405
    Given the service runs
    When GET /upload arrives
    Then the answer is 405
    And the header Allow is "POST"
