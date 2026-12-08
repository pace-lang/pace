#if !defined(_WIN32) && !defined(__APPLE__)
#define _POSIX_C_SOURCE 200809L
#define _DEFAULT_SOURCE
#endif

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <openssl/err.h>
#include <openssl/ssl.h>
#include <openssl/x509v3.h>

#include "../pace_runtime.h"

typedef struct PaceTlsConn {
    int64_t fd;
    SSL_CTX* ctx;
    SSL* ssl;
} PaceTlsConn;

static PaceResult pace_tls_err_str(const char* prefix, SSL* ssl, int ret) {
    unsigned long e = ERR_get_error();
    char buf[512];
    if (e != 0) {
        char errbuf[256];
        ERR_error_string_n(e, errbuf, sizeof(errbuf));
        snprintf(buf, sizeof(buf), "%s: %s", prefix, errbuf);
    } else if (ssl) {
        long vr = SSL_get_verify_result(ssl);
        if (vr != X509_V_OK) {
            snprintf(buf, sizeof(buf), "%s: %s", prefix, X509_verify_cert_error_string(vr));
        } else {
            int ssl_err = SSL_get_error(ssl, ret);
            snprintf(buf, sizeof(buf), "%s (SSL_get_error=%d)", prefix, ssl_err);
        }
    } else {
        snprintf(buf, sizeof(buf), "%s", prefix);
    }
    return (PaceResult){0, NULL, pace_string_new(buf)};
}

PaceResult pace_tls_connect(struct PaceString* host, int64_t port, int64_t timeout_ms) {
    if (!host || !host->data || host->data[0] == '\0' || port <= 0 || port > 65535) {
        return (PaceResult){0, NULL, pace_string_new("Invalid TLS host or port")};
    }

    int64_t start = pace_time_monotonic_ms();
    PaceResult tcp_res = pace_net_tcp_connect(host, port, timeout_ms);
    if (!tcp_res.is_ok) {
        return tcp_res;
    }
    int64_t fd = (int64_t)(intptr_t)tcp_res.value;

    SSL_CTX* ctx = SSL_CTX_new(TLS_client_method());
    if (!ctx) {
        pace_net_close(fd);
        return pace_tls_err_str("SSL_CTX_new failed", NULL, 0);
    }
    SSL_CTX_set_default_verify_paths(ctx);
    SSL_CTX_set_verify(ctx, SSL_VERIFY_PEER, NULL);

    SSL* ssl = SSL_new(ctx);
    if (!ssl) {
        SSL_CTX_free(ctx);
        pace_net_close(fd);
        return pace_tls_err_str("SSL_new failed", NULL, 0);
    }

    if (X509_VERIFY_PARAM_set1_ip_asc(SSL_get0_param(ssl), host->data) != 1) {
        SSL_set_tlsext_host_name(ssl, host->data);
        SSL_set1_host(ssl, host->data);
    }
    SSL_set_fd(ssl, (int)fd);

    for (;;) {
        ERR_clear_error();
        int rc = SSL_connect(ssl);
        if (rc == 1) {
            PaceTlsConn* conn = (PaceTlsConn*)mi_malloc(sizeof(PaceTlsConn));
            if (!conn) {
                SSL_free(ssl);
                SSL_CTX_free(ctx);
                pace_net_close(fd);
                return (PaceResult){0, NULL, pace_string_new("Out of memory")};
            }
            conn->fd = fd;
            conn->ctx = ctx;
            conn->ssl = ssl;
            return (PaceResult){1, (void*)(intptr_t)conn, NULL};
        }
        int err = SSL_get_error(ssl, rc);
        if (err == SSL_ERROR_WANT_READ || err == SSL_ERROR_WANT_WRITE) {
            int64_t rem = -1;
            if (timeout_ms >= 0) {
                rem = timeout_ms - (pace_time_monotonic_ms() - start);
                if (rem <= 0) {
                    SSL_free(ssl);
                    SSL_CTX_free(ctx);
                    pace_net_close(fd);
                    return (PaceResult){0, NULL, pace_string_new("TLS handshake timed out")};
                }
            }
            int ready = pace_net_wait_fd(fd, err == SSL_ERROR_WANT_WRITE ? 1 : 0, rem);
            if (ready == 0) {
                SSL_free(ssl);
                SSL_CTX_free(ctx);
                pace_net_close(fd);
                return (PaceResult){0, NULL, pace_string_new("TLS handshake timed out")};
            }
            if (ready < 0) {
                SSL_free(ssl);
                SSL_CTX_free(ctx);
                pace_net_close(fd);
                return (PaceResult){0, NULL, pace_string_new("TLS handshake poll failed")};
            }
            continue;
        }
        PaceResult out_err = pace_tls_err_str("TLS connect failed", ssl, rc);
        SSL_free(ssl);
        SSL_CTX_free(ctx);
        pace_net_close(fd);
        return out_err;
    }
}

PaceResult pace_tls_send(int64_t handle, struct PaceString* data) {
    if (handle == 0 || !data) {
        return (PaceResult){0, NULL, pace_string_new("Invalid TLS stream or data")};
    }
    PaceTlsConn* conn = (PaceTlsConn*)(intptr_t)handle;
    size_t total = data->length;
    size_t sent = 0;
    const char* ptr = data->data ? data->data : "";

    while (sent < total) {
        ERR_clear_error();
        int n = SSL_write(conn->ssl, ptr + sent, (int)(total - sent));
        if (n > 0) {
            sent += (size_t)n;
            continue;
        }
        int err = SSL_get_error(conn->ssl, n);
        if (err == SSL_ERROR_WANT_READ || err == SSL_ERROR_WANT_WRITE) {
            int ready = pace_net_wait_fd(conn->fd, err == SSL_ERROR_WANT_WRITE ? 1 : 0, 10000);
            if (ready <= 0) {
                return (PaceResult){0, NULL, pace_string_new(ready == 0 ? "TLS send timed out" : "TLS send poll failed")};
            }
            continue;
        }
        return pace_tls_err_str("TLS send failed", conn->ssl, n);
    }
    return (PaceResult){1, (void*)(intptr_t)sent, NULL};
}

PaceResult pace_tls_recv(int64_t handle, int64_t max_bytes, int64_t timeout_ms) {
    if (handle == 0) {
        return (PaceResult){0, NULL, pace_string_new("Invalid TLS stream")};
    }
    if (max_bytes <= 0) max_bytes = 4096;
    PaceTlsConn* conn = (PaceTlsConn*)(intptr_t)handle;
    char* buf = (char*)mi_malloc((size_t)max_bytes);
    if (!buf) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }

    int64_t start = pace_time_monotonic_ms();
    for (;;) {
        ERR_clear_error();
        int n = SSL_read(conn->ssl, buf, (int)max_bytes);
        if (n > 0) {
            struct PaceString* out = pace_string_from_len(buf, (size_t)n);
            mi_free(buf);
            return (PaceResult){1, out, NULL};
        }
        int err = SSL_get_error(conn->ssl, n);
        if (err == SSL_ERROR_ZERO_RETURN) {
            mi_free(buf);
            return (PaceResult){1, pace_string_new(""), NULL};
        }
        if (err == SSL_ERROR_WANT_READ || err == SSL_ERROR_WANT_WRITE) {
            int64_t rem = -1;
            if (timeout_ms >= 0) {
                rem = timeout_ms - (pace_time_monotonic_ms() - start);
                if (rem <= 0) {
                    mi_free(buf);
                    return (PaceResult){0, NULL, pace_string_new("TLS recv timed out")};
                }
            }
            int ready = pace_net_wait_fd(conn->fd, err == SSL_ERROR_WANT_WRITE ? 1 : 0, rem);
            if (ready == 0) {
                mi_free(buf);
                return (PaceResult){0, NULL, pace_string_new("TLS recv timed out")};
            }
            if (ready < 0) {
                mi_free(buf);
                return (PaceResult){0, NULL, pace_string_new("TLS recv poll failed")};
            }
            continue;
        }
        if (err == SSL_ERROR_SYSCALL && ERR_peek_error() == 0) {
            mi_free(buf);
            return (PaceResult){1, pace_string_new(""), NULL};
        }
        PaceResult out_err = pace_tls_err_str("TLS recv failed", conn->ssl, n);
        mi_free(buf);
        return out_err;
    }
}

void pace_tls_close(int64_t handle) {
    if (handle == 0) return;
    PaceTlsConn* conn = (PaceTlsConn*)(intptr_t)handle;
    if (conn->ssl) {
        SSL_shutdown(conn->ssl);
        SSL_free(conn->ssl);
    }
    if (conn->ctx) {
        SSL_CTX_free(conn->ctx);
    }
    pace_net_close(conn->fd);
    mi_free(conn);
}
