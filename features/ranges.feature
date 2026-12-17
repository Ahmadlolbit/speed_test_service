Feature: Ranges

  Scenario Outline: One range of a test file comes back with its place in the file
    Given the service runs
    When GET /download/test-1MB.bin arrives with the range "<range>"
    Then the answer is 206
    And the header Content-Range is "<content range>"
    And the header Content-Length is "<length>"
    And the body has <length> bytes

    Examples:
      | range               | content range                 | length  |
      | bytes=1048000-      | bytes 1048000-1048575/1048576 | 576     |
      | bytes=-100          | bytes 1048476-1048575/1048576 | 100     |
      | bytes=-2000000      | bytes 0-1048575/1048576       | 1048576 |
      | bytes=1048570-99999999 | bytes 1048570-1048575/1048576 | 6       |

  Scenario: No range gives the whole file
    Given the service runs
    When GET /download/test-1MB.bin arrives
    Then the answer is 200
    And the header Content-Length is "1048576"
    And the header Accept-Ranges is "bytes"
    And the header Content-Type is "application/octet-stream"
    And the header Cache-Control is "no-store"
    And the answer has no header Content-Range
    And the body has 1048576 bytes

  Scenario Outline: A range that is not one range inside the file answers 416
    Given the service runs
    When GET /download/test-1MB.bin arrives with the range "<range>"
    Then the answer is 416
    And the header Content-Range is "bytes */1048576"
    And the error code is "invalid_range"

    Examples:
      | range             |
      | bytes=1048576-    |
      | bytes=2000000-3000000 |
      | bytes=10-5        |
      | bytes=0-1,5-6     |
      | bytes=-0          |
      | lines=0-1         |
      | bytes=x-y         |

  Scenario: `HEAD` gets the headers of the range and no body
    Given the service runs
    When HEAD /download/test-5MB.bin arrives with the range "bytes=0-99"
    Then the answer is 206
    And the header Content-Range is "bytes 0-99/5242880"
    And the header Content-Length is "100"
    And the body is empty
    And the log has 1 call line for HEAD /download/test-5MB.bin with status 206

  Scenario: The call line counts the bytes that went
    Given the service runs
    When GET /download/test-10MB.bin arrives with the range "bytes=0-9999999"
    Then the answer is 206
    And the log has 1 call line for GET /download/test-10MB.bin with status 206
    And the call line for GET /download/test-10MB.bin says 10000000 bytes

  Scenario: Another method on a download answers 405 and writes no call line
    Given the service runs
    When POST /download/test-1MB.bin arrives
    Then the answer is 405
    And the header Allow is "GET, HEAD"
    And the body is the line "Method Not Allowed"
    And the log has 0 call lines
