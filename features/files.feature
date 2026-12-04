Feature: Files

  Scenario: `/api/files` lists the ten test files with their sizes in bytes
    Given the service runs
    When GET /api/files arrives as the SDK sends it
    Then the answer is 200
    And the header Content-Type is "application/json"
    And the files are:
      | name            | size       | label   |
      | test-1MB.bin    | 1048576    | 1 MB    |
      | test-5MB.bin    | 5242880    | 5 MB    |
      | test-10MB.bin   | 10485760   | 10 MB   |
      | test-25MB.bin   | 26214400   | 25 MB   |
      | test-50MB.bin   | 52428800   | 50 MB   |
      | test-100MB.bin  | 104857600  | 100 MB  |
      | test-200MB.bin  | 209715200  | 200 MB  |
      | test-300MB.bin  | 314572800  | 300 MB  |
      | test-500MB.bin  | 524288000  | 500 MB  |
      | test-1024MB.bin | 1073741824 | 1024 MB |

  Scenario: A call leaves one log line and /health none
    Given the service runs
    When GET /health arrives
    And GET /api/files arrives as the SDK sends it
    Then the log has 1 call line for GET /api/files with status 200
    And the log has 1 call line
