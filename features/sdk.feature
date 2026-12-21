Feature: SDK

  Scenario: A full run of SDK 1.0.3 gets every answer it needs
    Given the service runs with the username "user" and the password "pass"
    When SDK 1.0.3 runs a full test
    Then every answer was one the SDK accepts
    And the log has no line at level ERROR

  Scenario: A full run of SDK 1.1.0 gets every answer it needs
    Given the service runs with the username "user" and the password "pass"
    When SDK 1.1.0 runs a full test
    Then every answer was one the SDK accepts
    And the log has no line at level ERROR
