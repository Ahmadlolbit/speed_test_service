Feature: Upload

  Scenario Outline: An upload is read and dropped whatever its headers
    Given the service runs
    When POST /upload arrives with <upload>
    Then the answer is 204
    And the body is empty

    Examples:
      | upload                                      |
      | 65536 random bytes                          |
      | 16777216 random bytes and the SDK's headers |

  Scenario: An upload the client cuts is an ordinary call with status 400
    Given the service runs
    When an upload of 8388608 bytes is cut by the client after 1048576 bytes
    Then the log has 1 call line for POST /upload with status 400
    And the log has no line at level ERROR

  Scenario: An upload over 16 MiB answers 413
    Given the service runs
    When POST /upload arrives with 16777217 random bytes and the SDK's headers
    Then the answer is 413
    And the error code is "too_large"
