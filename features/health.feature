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

  Scenario: A running download ends when the service is told to stop
    Given the service runs
    And a download of the range "bytes=0-67108863" of test-1024MB.bin has read its first 65536 bytes
    When it is told to stop
    Then the download ends with all 67108864 bytes
    And it ends with exit code 0
    And the log says "http server stopped"
