Feature: Calls

  Scenario: A call line names the method, the path, the status and the bytes
    Given the setting DOWNLOAD_FILE_SIZES_MB is "1"
    And the service runs
    When GET /api/files?x=1 arrives
    Then the answer is 200
    And the log has 1 call line for GET /api/files with status 200
    And the call line for GET /api/files says 0 bytes

  Scenario: Another method on a known path answers 405 and writes no call line
    Given the service runs
    When POST /api/files arrives
    Then the answer is 405
    And the header Allow is "GET, HEAD"
    And the body is the line "Method Not Allowed"
    And the log has 0 call lines
