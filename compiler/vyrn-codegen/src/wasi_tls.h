/* The TLS client that `wasi_net.c` and `wasi_tls.c` share. */
#include "rustls.h"

/* The client that trusts the PEM certificates `pem` and no others, or the web's
   roots where `n` is 0; NULL when they do not load. Built once for each. */
const struct rustls_client_config* vyrn_tls_client(const uint8_t* pem, size_t n);

/* Whether `rr` says that the server's certificate does not verify. */
SHARED int untrusted(rustls_result rr) {
    return rustls_result_is_cert_error(rr) || rr == RUSTLS_RESULT_NO_CERTIFICATES_PRESENTED;
}
