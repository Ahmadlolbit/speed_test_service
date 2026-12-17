Feature: Routes

  Scenario: An unknown path answers 404 as the Go service does
    Given the service runs
    When GET /ping arrives
    Then the answer is 404
    And the header Content-Type is "text/plain; charset=utf-8"
    And the header X-Content-Type-Options is "nosniff"
    And the body is the line "404 page not found"
