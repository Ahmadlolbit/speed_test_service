Feature: Dev tokens

  Scenario: Without DEV_TOKEN_URL the dev route does not exist
    Given the service runs
    When POST /api/dev/token arrives
    Then the answer is 404
    And the log does not say "the dev token route is on"

  Scenario: With DEV_TOKEN_URL the dev route hands out a token the server takes
    Given the setting DEV_TOKEN_URL is "https://speedtest.example.com/"
    And the service runs
    Then the log has a line "the dev token route is on: anyone who can reach the server gets a token" at level WARN
    And the log does not say "access is open"
    When POST /api/dev/token arrives
    Then the answer is 200
    And the header Content-Type is "application/json"
    And the header Cache-Control is "no-store"
    And the field /data/url of the answer is "https://speedtest.example.com"
    And the token of the answer was signed for the dev issuer
    When GET /api/files arrives with the token of the last answer
    Then the answer is 200
    And the log holds no part of the token
    When GET /api/files arrives
    Then the answer is 401
    And the header WWW-Authenticate is "Bearer"

  Scenario: Another method on the dev route answers 405
    Given the setting DEV_TOKEN_URL is "https://speedtest.example.com"
    And the service runs
    When GET /api/dev/token arrives
    Then the answer is 405
    And the header Allow is "POST"

  Scenario: The dev route asks for the shared login when one is set
    Given the setting DEV_TOKEN_URL is "https://speedtest.example.com"
    And the service runs with the username "user" and the password "pass"
    When POST /api/dev/token arrives
    Then the answer is 401
    And the header WWW-Authenticate is "Basic realm="Speed Test""
    When POST /api/dev/token arrives with the username "user" and the password "pass"
    Then the answer is 200
    When GET /download/test-1MB.bin arrives with the token of the last answer
    Then the answer is 200

  Scenario: A dev token passes a list of issuers that does not name dev
    Given the setting DEV_TOKEN_URL is "https://speedtest.example.com"
    And the service takes tokens signed by the test key
    And the setting TOKEN_ISSUERS is "brand-a"
    And the service runs
    When POST /api/dev/token arrives
    And GET /api/files arrives with the token of the last answer
    Then the answer is 200
    When GET /api/files arrives with a token of the test key
    Then the answer is 200

  Scenario: Only the dev key signs a dev token
    Given the setting DEV_TOKEN_URL is "https://speedtest.example.com"
    And the service takes tokens signed by the test key
    And the service runs
    When GET /api/files arrives with a token of the test key for the dev issuer
    Then the answer is 401
    And the log says ""reason":"issuer""

  Scenario: TOKEN_ISSUERS may not list dev
    Given TOKEN_ISSUERS is set to "brand-a,dev"
    When the service starts
    Then it stops and names every bad value
    And the log says "TOKEN_ISSUERS: dev is kept for the tokens of the dev token route"
