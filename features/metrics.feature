Feature: Metrics

  Scenario: The metrics port answers only GET /metrics in the Prometheus text format
    Given the service has a metrics port
    And the service runs
    Then the log has a line "starting metrics server" at level INFO
    When GET /metrics arrives on the metrics port
    Then the answer is 200
    And the header Content-Type is "text/plain; version=0.0.4; charset=utf-8"
    When POST /metrics arrives on the metrics port
    Then the answer is 405
    And the header Allow is "GET, HEAD"
    When GET /health arrives on the metrics port
    Then the answer is 404
    When GET /api/files arrives on the metrics port
    Then the answer is 404
    When GET /metrics arrives
    Then the answer is 404
    And the log has 0 call lines

  Scenario: Without METRICS_ADDR there is no metrics port and the main port has no /metrics
    Given the service runs
    When GET /metrics arrives
    Then the answer is 404
    And the log does not say "starting metrics server"

  Scenario: Calls are counted as they are logged, under their route
    Given the service takes tokens signed by the test key
    And the service has a metrics port
    And the service runs
    When GET /api/files arrives with a token of the test key
    And GET /download/test-1MB.bin arrives with a token of the test key
    And GET /download/test-2MB.bin arrives with a token of the test key
    And GET /api/files arrives
    And POST /api/files arrives
    And GET /health arrives
    And GET /nowhere arrives
    And GET /metrics arrives on the metrics port
    Then the log has 4 call lines
    And the metrics show "speed_test_calls_total{path="/api/files",status="200"} 1"
    And the metrics show "speed_test_calls_total{path="/download/{fileName}",status="200"} 1"
    And the metrics show "speed_test_calls_total{path="/download/{fileName}",status="404"} 1"
    And the metrics show "speed_test_calls_total{path="/api/files",status="401"} 1"
    And the metrics show "speed_test_unauthorized_total{reason="missing"} 1"
    And the metrics show "speed_test_bytes_total{direction="download"} 1048576"
    And the metrics do not mention "status="405""
    And the metrics do not mention "/health"
    And the metrics do not mention "/nowhere"
    And the metrics do not mention "test-2MB"
    And the metrics do not mention "/metrics"

  Scenario: A refused token is counted by its reason
    Given the service takes tokens signed by the test key
    And the service has a metrics port
    And the service runs
    When GET /api/files arrives with a token of another key
    And GET /api/files arrives with a token of the test key that ended 60 seconds ago
    Then the metrics show "speed_test_unauthorized_total{reason="signature"} 1"
    And the metrics show "speed_test_unauthorized_total{reason="expired"} 1"

  Scenario: Upload bytes and results are counted
    Given the service has a metrics port
    And the service runs
    When POST /upload arrives with 1000 random bytes
    And POST /api/results arrives with the body:
      """
      {"ping_ms":23.4,"download_mbps":48.21,"upload_mbps":11.07}
      """
    Then the answer is 204
    And the metrics show "speed_test_bytes_total{direction="upload"} 1000"
    And the metrics show "speed_test_results_total{brand="none"} 1"
    And the metrics show "speed_test_result_ping_ms_bucket{le="50"} 1"
    And the metrics show "speed_test_result_ping_ms_count 1"
    And the metrics show "speed_test_result_download_mbps_bucket{le="20"} 0"
    And the metrics show "speed_test_result_download_mbps_bucket{le="50"} 1"
    And the metrics show "speed_test_result_upload_mbps_count 1"
    And the metrics show "speed_test_results_not_stored_total 0"

  Scenario: A bad result is not counted
    Given the service has a metrics port
    And the service runs
    When POST /api/results arrives with the body:
      """
      {"ping_ms":-1,"download_mbps":1,"upload_mbps":1}
      """
    Then the answer is 422
    And the metrics do not mention "speed_test_results_total{"
    And the metrics show "speed_test_result_ping_ms_count 0"

  Scenario: The gauge shows the transfers that hold a place
    Given the service has a metrics port
    And the service runs
    Then the metrics show "speed_test_transfers 0"
    When a connection asks for the range "bytes=0-1073741823" of test-1024MB.bin and reads nothing
    Then the metrics show "speed_test_transfers 1"
    When the client closes the connection
    Then the metrics show "speed_test_transfers 0"

  Scenario: The metrics port stops with the service
    Given the service has a metrics port
    And the service runs
    When it is told to stop
    Then it ends with exit code 0
    And the metrics port takes no connection

  Scenario: A taken metrics port stops the start
    Given the metrics port is taken
    When the service starts
    Then it ends with exit code 1
    And the log says "address already in use"
    And the log says "listen on"
