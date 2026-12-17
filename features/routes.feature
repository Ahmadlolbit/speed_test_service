Feature: Routes

  Scenario: An unknown path answers 404 as the Go service does
    Given the service runs
    When GET /ping arrives
    Then the answer is 404
    And the header Content-Type is "text/plain; charset=utf-8"
    And the header X-Content-Type-Options is "nosniff"
    And the body is the line "404 page not found"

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

  Scenario: Header names go out in title case
    Given the service runs
    When a connection sends "GET /health HTTP/1.1\r\nHost: speedtest.example.com\r\n\r\n"
    Then the connection gets an answer with status 200
    And the answer on the connection has the line "Content-Type: application/octet-stream"
    And the answer on the connection has the line "Cache-Control: no-store"
    And the answer on the connection has the line "Content-Length: 2"
    And the body on the connection is "OK"

  Scenario Outline: Another method on `/health` answers 405 as the Go service does
    Given the service runs
    When <method> /health arrives
    Then the answer is 405
    And the header Allow is "GET, HEAD"
    And the header Content-Type is "text/plain; charset=utf-8"
    And the header X-Content-Type-Options is "nosniff"
    And the body is the line "Method Not Allowed"

    Examples:
      | method  |
      | POST    |
      | DELETE  |
      | OPTIONS |

  Scenario: A path that is not clean is sent to the clean one
    Given the service runs
    When GET //health arrives
    Then the answer is 307
    And the header Location is "/health"
    And the header Content-Type is "text/html; charset=utf-8"
    And the header Content-Length is "43"
