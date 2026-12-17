Feature: Connections

  Scenario: A connection that sends no complete header in time is closed
    Given the setting HEADER_TIMEOUT_SECONDS is "3"
    And the service runs
    When a connection sends "GET /health HTTP/1.1\r\nHost: speedtest.example.com\r\n"
    Then the connection is still open after 1 second
    And the connection is closed within 5 seconds

  Scenario: A header that is completed in time is answered
    Given the setting HEADER_TIMEOUT_SECONDS is "3"
    And the service runs
    When a connection sends "GET /health HTTP/1.1\r\n"
    Then the connection is still open after 1 second
    When the connection sends "Host: speedtest.example.com\r\n\r\n"
    Then the connection gets an answer with status 200

  Scenario: A kept-alive connection waits for the idle timeout, not the header timeout
    Given the setting HEADER_TIMEOUT_SECONDS is "1"
    And the setting IDLE_TIMEOUT_SECONDS is "6"
    And the service runs
    When a connection sends "GET /health HTTP/1.1\r\nHost: speedtest.example.com\r\n\r\n"
    Then the connection gets an answer with status 200
    And the connection is still open after 3 seconds
    When the connection sends "GET /health HTTP/1.1\r\nHost: speedtest.example.com\r\n\r\n"
    Then the connection gets an answer with status 200
    And the connection is closed within 8 seconds

  Scenario: A stop does not wait for a connection with no call
    Given the setting SHUTDOWN_GRACE_SECONDS is "25"
    And the service runs
    When a connection sends "GET /health HTTP/1.1\r\nHost: speedtest.example.com\r\n\r\n"
    Then the connection gets an answer with status 200
    When it is told to stop
    Then it ends with exit code 0
    And it stopped within 2 seconds
    And the connection is closed within 1 second

  Scenario: A stop does not wait for a header that never ends
    Given the setting SHUTDOWN_GRACE_SECONDS is "25"
    And the service runs
    When a connection sends "GET /health HTTP/1.1\r\n"
    And it is told to stop
    Then it ends with exit code 0
    And it stopped within 2 seconds

  Scenario: After a stop no new connection is taken
    Given the service runs
    When it is told to stop
    Then a new connection is refused

  Scenario: The answer to a HEAD on a kept-alive connection has headers and no body
    Given the service runs
    When a connection sends "HEAD /health HTTP/1.1\r\nHost: speedtest.example.com\r\n\r\nGET /health HTTP/1.1\r\nHost: speedtest.example.com\r\n\r\n"
    Then the connection gets an answer with status 200
    And the answer on the connection has the line "Content-Length: 2"
    And the body on the connection is ""
    And the connection gets an answer with status 200
    And the body on the connection is "OK"
