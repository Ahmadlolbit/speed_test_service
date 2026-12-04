Feature: Download

  Scenario: A range of a test file comes back whole
    Given the service runs
    When GET /download/test-1MB.bin arrives with the range "bytes=0-262143"
    Then the answer is 206
    And the header Content-Range is "bytes 0-262143/1048576"
    And the header Content-Length is "262144"
    And the header Accept-Ranges is "bytes"
    And the header Content-Type is "application/octet-stream"
    And the header Cache-Control is "no-store"
    And the answer has no header Last-Modified
    And the answer has no header ETag
    And the body has 262144 bytes

  Scenario: An unknown test file answers 404
    Given the service runs
    When GET /download/test-2MB.bin arrives with the range "bytes=0-1"
    Then the answer is 404
    And the error code is "unknown_file"
