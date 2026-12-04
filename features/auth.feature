Feature: Auth

  Scenario Outline: One credential without the other stops the start
    Given <given> is set to "user"
    When the service starts
    Then it stops and names every bad value
    And the log says "<missing>: must be set when <given> is set"

    Examples:
      | given               | missing             |
      | BASIC_AUTH_USERNAME | BASIC_AUTH_PASSWORD |
      | BASIC_AUTH_PASSWORD | BASIC_AUTH_USERNAME |

  Scenario Outline: A call without the right credentials answers 401
    Given the service runs with the username "user" and the password "pass"
    When <method> <path> arrives as the SDK sends it <credentials>
    Then the answer is 401
    And the header WWW-Authenticate is "Basic realm="Speed Test""
    And the error code is "unauthenticated"
    And the log has 1 call line for <method> <path> with status 401

    Examples:
      | method | path                   | credentials                                       |
      | GET    | /api/files             | without credentials                               |
      | GET    | /download/test-1MB.bin | without credentials                               |
      | POST   | /upload                | without credentials                               |
      | GET    | /api/files             | with the username "user" and the password "wrong" |
      | GET    | /api/files             | with the username "wrong" and the password "pass" |

  Scenario Outline: A call with the right credentials passes
    Given the service runs with the username "user" and the password "pass"
    When <method> <path> arrives as the SDK sends it with the username "user" and the password "pass"
    Then the answer is <status>
    And the log has 1 call line for <method> <path> with status <status>

    Examples:
      | method | path                   | status |
      | GET    | /api/files             | 200    |
      | GET    | /download/test-1MB.bin | 206    |
      | POST   | /upload                | 204    |

  Scenario: `/health` stays open with credentials set
    Given the service runs with the username "user" and the password "pass"
    When GET /health arrives
    Then the answer is 200
    And the body is "OK"
    When GET /health arrives with the username "user" and the password "wrong"
    Then the answer is 200
    And the body is "OK"

  Scenario: An unknown path answers 404 without credentials
    Given the service runs with the username "user" and the password "pass"
    When GET /ping arrives
    Then the answer is 404
    And the answer has no header WWW-Authenticate
