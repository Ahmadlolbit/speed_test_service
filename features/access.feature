Feature: Access

  Scenario: A server with no door set says at start that it is open to everyone
    Given the service runs
    Then the log says "access is open"
    When GET /api/files arrives with the headers:
      | name          | value       |
      | Authorization | Basic !!!!  |
    Then the answer is 200

  Scenario: A server with the shared login set is not open
    Given the service runs with the username "user" and the password "pass"
    Then the log does not say "access is open"

  Scenario: Another method on a protected path answers 405 before the login is asked
    Given the service runs with the username "user" and the password "pass"
    When POST /api/files arrives
    Then the answer is 405
    And the answer has no header WWW-Authenticate
    And the log has 0 call lines

  Scenario: A long path is cut at 256 bytes in the log
    Given the service runs with the username "user" and the password "pass"
    When GET /download/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa arrives
    Then the answer is 401
    And the "unauthorized" line names a path of 256 bytes

  Scenario Outline: A refused call names the reason in the log and never the header
    Given the service runs with the username "user" and the password "pass"
    When GET /api/files arrives with the headers:
      | name          | value           |
      | Authorization | <authorization> |
    Then the answer is 401
    And the log has a line "unauthorized" at level INFO
    And the log says ""reason":"<reason>""
    And the log does not say "<authorization>"

    Examples:
      | authorization            | reason    |
      | Basic dXNlcjp3cm9uZw==   | login     |
      | Basic dXNlcg==           | malformed |
      | Bearer abc.def.ghi       | malformed |

  Scenario: A call without the header is refused as missing
    Given the service runs with the username "user" and the password "pass"
    When GET /api/files arrives
    Then the answer is 401
    And the log says ""reason":"missing""
