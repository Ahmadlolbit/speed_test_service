Feature: Stalls

  Scenario: A download whose client takes no byte is cut
    Given the setting STALL_TIMEOUT_SECONDS is "2"
    And the service runs
    When a connection asks for the range "bytes=0-1073741823" of test-1024MB.bin and reads nothing
    Then after 6 seconds the connection ends before 67108864 bytes have arrived
    And the log has 1 call line for GET /download/test-1024MB.bin with status 206

  Scenario: An upload that sends no byte answers 408 and the connection is closed
    Given the setting STALL_TIMEOUT_SECONDS is "1"
    And the service runs
    When a connection sends "POST /upload HTTP/1.1\r\nHost: speedtest.example.com\r\nContent-Length: 1000\r\n\r\n0123456789"
    Then the connection gets an answer with status 408
    And the answer on the connection has the line "Connection: close"
    And the body on the connection is the line "{"error":{"code":"stalled","message":"The body stopped arriving."}}"
    And the connection is closed within 2 seconds
    And the log has 1 call line for POST /upload with status 408

  Scenario: An upload that keeps sending is not cut
    Given the setting STALL_TIMEOUT_SECONDS is "3"
    And the service runs
    When a connection sends "POST /upload HTTP/1.1\r\nHost: speedtest.example.com\r\nContent-Length: 30\r\n\r\n0123456789"
    Then the connection is still open after 1 second
    When the connection sends "0123456789"
    Then the connection is still open after 1 second
    When the connection sends "0123456789"
    Then the connection gets an answer with status 204

  Scenario: A slow reader that keeps reading is not cut
    Given the setting STALL_TIMEOUT_SECONDS is "2"
    And the service runs
    When a connection with a small window asks for the range "bytes=0-1073741823" of test-1024MB.bin
    Then the connection reads 20000 bytes a second for 10 seconds without being cut

  Scenario: A slow reader that stops is cut
    Given the setting STALL_TIMEOUT_SECONDS is "2"
    And the service runs
    When a connection with a small window asks for the range "bytes=0-1073741823" of test-1024MB.bin
    Then the connection reads 20000 bytes a second for 3 seconds without being cut
    And after 6 seconds the connection ends before 67108864 bytes have arrived
