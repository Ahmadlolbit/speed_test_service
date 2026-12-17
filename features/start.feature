Feature: Start

  Scenario: The service starts and stops cleanly when told to
    Given the service runs
    Then the log has a line "starting http server" at level INFO
    When it is told to stop
    Then it ends with exit code 0
    And the log says "http server stopped"
    And the log has no line at level ERROR

  Scenario: Every bad value is named at once and the start stops
    Given LOG_LEVEL is set to "loud"
    And HTTP_ADDR is set to "8080"
    And DOWNLOAD_FILE_SIZES_MB is set to "1,0"
    And TOKEN_PUBLIC_KEYS is set to "not-a-key"
    When the service starts
    Then it stops and names every bad value
    And it ends with exit code 1
    And the log says "LOG_LEVEL: must be debug, info, warn or error"
    And the log says "DOWNLOAD_FILE_SIZES_MB: 0 is not a whole number above 0"

  Scenario: An empty value counts as not set
    Given the setting LOG_LEVEL is ""
    And the setting UPLOAD_MAX_BYTES is ""
    And the service runs
    Then the log says "starting http server"

  Scenario: A port already in use stops the start
    Given the port of the service is taken
    When the service starts
    Then it stops
    And it ends with exit code 1
    And the log has a line "exiting" at level ERROR
    And the log says "already in use"

  Scenario: The log writes a line for a person when asked
    Given the setting LOG_FORMAT is "text"
    And the service runs
    Then the log says "level=INFO msg="starting http server" addr="

  Scenario: The log leaves out lines below its level
    Given the setting LOG_LEVEL is "WARN"
    And the service runs
    Then the log does not say "starting http server"
    And the log says "access is open"

  Scenario: The log keeps lines at and above its level
    Given the setting LOG_LEVEL is "WARN"
    And the port of the service is taken
    When the service starts
    Then it stops
    And the log has a line "exiting" at level ERROR
    And the log does not say "level":"INFO"
