Feature: Health

  Scenario: `GET /health` answers OK
    Given the service runs
    When GET /health arrives
    Then the answer is 200
    And the header Content-Type is "application/octet-stream"
    And the header Cache-Control is "no-store"
    And the body is "OK"

  Scenario: `HEAD /health` answers with the same headers and no body
    Given the service runs
    When HEAD /health arrives
    Then the answer is 200
    And the header Content-Type is "application/octet-stream"
    And the header Cache-Control is "no-store"
    And the header Content-Length is "2"
    And the body is empty
