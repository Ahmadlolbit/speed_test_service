Feature: Transfers

  Scenario: One more transfer than MAX_TRANSFERS answers 503 until a place is free
    Given the setting MAX_TRANSFERS is "1"
    And the service runs
    When a connection asks for the range "bytes=0-1073741823" of test-1024MB.bin and reads nothing
    And GET /download/test-1MB.bin arrives with the range "bytes=0-99"
    Then the answer is 503
    And the header Retry-After is "1"
    And the error code is "server_full"
    When POST /upload arrives with 1000 random bytes
    Then the answer is 503
    When the client closes the connection
    Then the log has 1 call line for GET /download/test-1024MB.bin with status 206
    When GET /download/test-1MB.bin arrives with the range "bytes=0-99"
    Then the answer is 206
    When POST /upload arrives with 1000 random bytes
    Then the answer is 204
    When POST /upload arrives with 1000 random bytes
    Then the answer is 204

  Scenario: Calls that move no test bytes take no place
    Given the setting MAX_TRANSFERS is "1"
    And the service runs
    When a connection asks for the range "bytes=0-1073741823" of test-1024MB.bin and reads nothing
    And HEAD /download/test-1MB.bin arrives with the range "bytes=0-99"
    Then the answer is 206
    When GET /download/test-1MB.bin arrives with the range "bytes=5000000-"
    Then the answer is 416
    When GET /api/files arrives
    Then the answer is 200
    When the client closes the connection
    Then the log has 1 call line for GET /download/test-1024MB.bin with status 206
