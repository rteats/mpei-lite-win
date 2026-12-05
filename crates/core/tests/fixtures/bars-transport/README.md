Synthetic loopback-only TLS and gzip fixtures. The CA and RSA leaf were
generated for these tests; the leaf certificate is valid only for
`localhost`. The P12 password and its private key are intentionally public
test data, unrelated to any application or real BARS credential. The CA
private key is not retained. The test client adds the CA in memory and never
installs it in the OS or uses it to reach BARS. Do not reuse the identity
outside the loopback test.

The gzip bodies are "synthetic HTML" and 1,000,001 repetitions of "x".
