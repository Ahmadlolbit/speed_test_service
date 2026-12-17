Feature: Info

  Scenario: `/api/info` answers the client's address and the server's texts
    Given the setting SERVER_LOCATION is "Example City"
    And the setting SERVER_DESCRIPTION is "Example server"
    And the service runs
    When GET /api/info arrives
    Then the answer is 200
    And the header Content-Type is "application/json"
    And the header Cache-Control is "no-store"
    And the body is the line "{"ip":"127.0.0.1","server":{"location":"Example City","description":"Example server"}}"

  Scenario: Both texts are there when nothing is set
    Given the service runs
    When GET /api/info arrives
    Then the answer is 200
    And the body is the line "{"ip":"127.0.0.1","server":{"location":"","description":""}}"

  Scenario: A forwarded address from a peer that is not trusted is ignored
    Given the service runs
    When GET /api/info arrives with the headers:
      | name            | value        |
      | X-Forwarded-For | 203.0.113.50 |
    Then the answer is 200
    And the client's address is "127.0.0.1"

  Scenario: A trusted proxy hands on the client's address
    Given the setting TRUSTED_PROXIES is "127.0.0.1, 203.0.113.0/28"
    And the service runs
    When GET /api/info arrives with the headers:
      | name            | value                                |
      | X-Forwarded-For | 203.0.113.66, 203.0.113.50, 203.0.113.2   |
    Then the answer is 200
    And the client's address is "203.0.113.50"

  Scenario: A port on a forwarded entry is cut off
    Given the setting TRUSTED_PROXIES is "127.0.0.1"
    And the service runs
    When GET /api/info arrives with the headers:
      | name            | value                                   |
      | X-Forwarded-For | 203.0.113.66, [2001:db8::7]:1234        |
    Then the client's address is "2001:db8::7"

  Scenario: A forwarded entry that is not an address stops the walk at the peer
    Given the setting TRUSTED_PROXIES is "127.0.0.1"
    And the service runs
    When GET /api/info arrives with the headers:
      | name            | value                 |
      | X-Forwarded-For | 203.0.113.66, unknown |
    Then the client's address is "127.0.0.1"

  Scenario: A trusted proxy that hands on nothing is the client
    Given the setting TRUSTED_PROXIES is "127.0.0.0/8"
    And the service runs
    When GET /api/info arrives
    Then the client's address is "127.0.0.1"

  Scenario: An IPv4 client written inside IPv6 is answered as IPv4
    Given the setting TRUSTED_PROXIES is "127.0.0.1"
    And the service runs
    When GET /api/info arrives with the headers:
      | name            | value               |
      | X-Forwarded-For | ::ffff:203.0.113.50 |
    Then the client's address is "203.0.113.50"

  Scenario: On the default listener an IPv4 call through a trusted IPv4 range gives the IPv4 client
    Given the service listens on every address of its port
    And the setting TRUSTED_PROXIES is "127.0.0.0/8"
    And the service runs
    When GET /api/info arrives with the headers:
      | name            | value         |
      | X-Forwarded-For | 203.0.113.50  |
    Then the client's address is "203.0.113.50"

  Scenario: On the default listener an IPv4 peer is answered as IPv4
    Given the service listens on every address of its port
    And the service runs
    When GET /api/info arrives
    Then the client's address is "127.0.0.1"

  Scenario: An IPv6 client is answered as IPv6
    Given the setting TRUSTED_PROXIES is "127.0.0.1"
    And the service runs
    When GET /api/info arrives with the headers:
      | name            | value         |
      | X-Forwarded-For | 2001:db8::7   |
    Then the client's address is "2001:db8::7"

  Scenario Outline: The texts follow the app's language
    Given the setting SERVER_LOCATION is "Example City"
    And the setting SERVER_LOCATION_AR is "مدينة تجريبية"
    And the setting SERVER_LOCATION_CKB is "شاری تاقیکاری"
    And the setting SERVER_DESCRIPTION is "Example server"
    And the setting SERVER_DESCRIPTION_AR is "خادم تجريبي"
    And the service runs
    When GET /api/info arrives with the headers:
      | name            | value      |
      | Accept-Language | <language> |
    Then the answer is 200
    And the server's location is "<location>"
    And the server's description is "<description>"

    Examples:
      | language           | location      | description    |
      | ar                 | مدينة تجريبية | خادم تجريبي |
      | ar-001              | مدينة تجريبية | خادم تجريبي |
      | ckb                | شاری تاقیکاری | Example server    |
      | en                 | Example City   | Example server    |
      | fr                 | Example City   | Example server    |
      | fr, ckb;q=0.9, ar;q=0.8 | شاری تاقیکاری | خادم تجريبي |
      | ar;q=0.2, ckb;q=0.7 | شاری تاقیکاری | خادم تجريبي |

  Scenario: Without a language the texts are the default ones
    Given the setting SERVER_LOCATION is "Example City"
    And the setting SERVER_LOCATION_AR is "مدينة تجريبية"
    And the service runs
    When GET /api/info arrives
    Then the server's location is "Example City"
