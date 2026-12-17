Feature: Tokens

  Scenario Outline: A call with a good token passes
    Given the service takes tokens signed by the test key
    And the service runs
    When <method> <path> arrives with a token of the test key
    Then the answer is <status>
    And the log has 1 call line for <method> <path> with status <status>
    And the log holds no part of the token
    And the log does not say "access is open"

    Examples:
      | method | path                   | status |
      | GET    | /api/files             | 200    |
      | GET    | /download/test-1MB.bin | 200    |
      | POST   | /upload                | 204    |

  Scenario: A call without a token answers 401 with the Bearer challenge
    Given the service takes tokens signed by the test key
    And the service runs
    When GET /api/files arrives
    Then the answer is 401
    And the header WWW-Authenticate is "Bearer"
    And the error code is "unauthenticated"
    And the log says ""reason":"missing""
    And the log has 1 call line for GET /api/files with status 401

  Scenario Outline: A wrong token answers 401 and the log names the reason, never the token
    Given the service takes tokens signed by the test key
    And the service runs
    When GET /api/files arrives with <token>
    Then the answer is 401
    And the header WWW-Authenticate is "Bearer"
    And the log says ""reason":"<reason>""
    And the log holds no part of the token

    Examples:
      | token                                           | reason    |
      | a token of another key                          | signature |
      | a token of the test key that ended 11 seconds ago | expired   |
      | a token of the test key that starts in 60 seconds | not_yet   |

  Scenario: A token that ended inside the leeway still passes
    Given the service takes tokens signed by the test key
    And the service runs
    When GET /api/files arrives with a token of the test key that ended 5 seconds ago
    Then the answer is 200

  Scenario: A token without a jti is refused as malformed
    Given the service takes tokens signed by the test key
    And the service runs
    When GET /api/files arrives with a token of the test key with the claims:
      | claim | value |
      | jti   | null  |
    Then the answer is 401
    And the log says ""reason":"malformed""

  Scenario: The shared login and tokens together take either
    Given the service takes tokens signed by the test key
    And the service runs with the username "user" and the password "pass"
    When GET /api/files arrives with a token of the test key
    Then the answer is 200
    When GET /api/files arrives with the username "user" and the password "pass"
    Then the answer is 200
    When GET /api/files arrives
    Then the answer is 401
    And the header WWW-Authenticate has the values "Bearer" and "Basic realm="Speed Test""

  Scenario: Another method answers 405 before a token is asked
    Given the service takes tokens signed by the test key
    And the service runs
    When DELETE /upload arrives
    Then the answer is 405
    And the answer has no header WWW-Authenticate
    And the log has 0 call lines

  Scenario Outline: A token for another audience or of an unlisted brand is refused
    Given the service takes tokens signed by the test key
    And the setting TOKEN_ISSUERS is "brand-a,brand-c"
    And the service runs
    When GET /api/files arrives with a token of the test key with the claims:
      | claim   | value     |
      | <claim> | <value>   |
    Then the answer is <status>

    Examples:
      | claim | value                    | status |
      | iss   | "brand-a"                | 200    |
      | iss   | "brand-c"                | 200    |
      | iss   | "brand-b"                | 401    |
      | iss   | null                     | 401    |
      | aud   | ["other", "speed-test"]  | 200    |
      | aud   | "other"                  | 401    |
      | aud   | ["other"]                | 401    |

  Scenario: TOKEN_AUDIENCE names the audience
    Given the service takes tokens signed by the test key
    And the setting TOKEN_AUDIENCE is "speed-test-2"
    And the service runs
    When GET /api/files arrives with a token of the test key
    Then the answer is 401
    And the log says ""reason":"audience""
    When GET /api/files arrives with a token of the test key with the claims:
      | claim | value          |
      | aud   | "speed-test-2" |
    Then the answer is 200
