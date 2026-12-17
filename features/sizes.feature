Feature: Sizes

  Scenario: The sizes come from DOWNLOAD_FILE_SIZES_MB in their order
    Given the setting DOWNLOAD_FILE_SIZES_MB is "10, 1,2048"
    And the service runs
    When GET /api/files arrives
    Then the answer is 200
    And the files are:
      | name            | size       | label   |
      | test-10MB.bin   | 10485760   | 10 MB   |
      | test-1MB.bin    | 1048576    | 1 MB    |
      | test-2048MB.bin | 2147483648 | 2048 MB |
    And the body is the line "{"files":[{"name":"test-10MB.bin","size":10485760,"label":"10 MB"},{"name":"test-1MB.bin","size":1048576,"label":"1 MB"},{"name":"test-2048MB.bin","size":2147483648,"label":"2048 MB"}]}"

  Scenario: `HEAD /api/files` answers with the headers of the list and no body
    Given the setting DOWNLOAD_FILE_SIZES_MB is "1"
    And the service runs
    When HEAD /api/files arrives
    Then the answer is 200
    And the header Content-Type is "application/json"
    And the header Content-Length is "66"
    And the body is empty

  Scenario Outline: A bad list of sizes stops the start
    Given DOWNLOAD_FILE_SIZES_MB is set to "<sizes>"
    When the service starts
    Then it stops and names every bad value
    And the log says "DOWNLOAD_FILE_SIZES_MB: <reason>"

    Examples:
      | sizes | reason                            |
      | 1,5,1 | 1 is listed twice                 |
      | 1,0   | 0 is not a whole number above 0   |
      | 1,2.5 | 2.5 is not a whole number above 0 |
