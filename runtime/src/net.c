#if !defined(_WIN32) && !defined(__APPLE__)
#define _POSIX_C_SOURCE 200809L
#define _DEFAULT_SOURCE
#endif

#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <winsock2.h>
#include <ws2tcpip.h>
typedef SOCKET pace_sock_t;
#define PACE_INVALID_SOCK INVALID_SOCKET
#define pace_close_sock(s) closesocket(s)
#else
#include <arpa/inet.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <unistd.h>
typedef int pace_sock_t;
#define PACE_INVALID_SOCK (-1)
#define pace_close_sock(s) close(s)
#endif

#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif

#ifdef _WIN32
static inline int pace_net_clamp_win_len(size_t n) {
    return n > (size_t)INT_MAX ? INT_MAX : (int)n;
}
#endif

#include "../pace_runtime.h"

static void pace_net_init_once(void) {
#ifdef _WIN32
    static int inited = 0;
    if (!inited) {
        WSADATA wsa;
        WSAStartup(MAKEWORD(2, 2), &wsa);
        inited = 1;
    }
#endif
}

static int pace_net_last_err(void) {
#ifdef _WIN32
    return WSAGetLastError();
#else
    return errno;
#endif
}

static int pace_net_is_wouldblock(int err) {
#ifdef _WIN32
    return err == WSAEWOULDBLOCK || err == WSAEINPROGRESS;
#else
    return err == EAGAIN || err == EWOULDBLOCK || err == EINPROGRESS || err == EINTR;
#endif
}

static PaceResult pace_net_err_str(const char* prefix, int err) {
    char buf[256];
    snprintf(buf, sizeof(buf), "%s: %s", prefix, strerror(err));
    return (PaceResult){0, NULL, pace_string_new(buf)};
}

static int pace_net_set_nonblocking(pace_sock_t fd) {
#ifdef _WIN32
    u_long mode = 1;
    return ioctlsocket(fd, FIONBIO, &mode) == 0 ? 0 : -1;
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) return -1;
    return fcntl(fd, F_SETFL, flags | O_NONBLOCK) == 0 ? 0 : -1;
#endif
}

static int pace_net_wait_ready(pace_sock_t fd, int for_write, int64_t timeout_ms) {
    int64_t start = pace_time_monotonic_ms();
    int in_fiber = pace_in_fiber();
    for (;;) {
#ifdef _WIN32
        WSAPOLLFD pfd;
        pfd.fd = fd;
        pfd.events = for_write ? POLLOUT : POLLIN;
        pfd.revents = 0;
        int wait = 0;
        if (!in_fiber) {
            if (timeout_ms < 0) {
                wait = 100;
            } else {
                int64_t elapsed = pace_time_monotonic_ms() - start;
                int64_t rem = timeout_ms - elapsed;
                if (rem <= 0) return 0;
                wait = (int)(rem > 100 ? 100 : rem);
            }
        }
        int rc = WSAPoll(&pfd, 1, wait);
#else
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = for_write ? POLLOUT : POLLIN;
        pfd.revents = 0;
        int wait = 0;
        if (!in_fiber) {
            if (timeout_ms < 0) {
                wait = 100;
            } else {
                int64_t elapsed = pace_time_monotonic_ms() - start;
                int64_t rem = timeout_ms - elapsed;
                if (rem <= 0) return 0;
                wait = (int)(rem > 100 ? 100 : rem);
            }
        }
        int rc = poll(&pfd, 1, wait);
#endif
        if (rc > 0) {
            if (pfd.revents & (POLLERR | POLLNVAL)) {
                return -1;
            }
            return 1;
        }
        if (rc < 0) {
            int err = pace_net_last_err();
            if (err == EINTR) continue;
            return -1;
        }
        if (timeout_ms >= 0) {
            int64_t elapsed = pace_time_monotonic_ms() - start;
            if (elapsed >= timeout_ms) {
                return 0;
            }
        }
        if (in_fiber) {
            pace_fiber_yield_ms(1);
        }
    }
}

int pace_net_wait_fd(int64_t fd, int write_ready, int64_t timeout_ms) {
    return pace_net_wait_ready((pace_sock_t)fd, write_ready, timeout_ms);
}

PaceResult pace_net_tcp_connect(struct PaceString* host, int64_t port, int64_t timeout_ms) {
    pace_net_init_once();
    if (!host || !host->data || port < 0 || port > 65535) {
        return (PaceResult){0, NULL, pace_string_new("Invalid host or port")};
    }
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%lld", (long long)port);
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo* res = NULL;
    int gai = getaddrinfo(host->data, port_str, &hints, &res);
    if (gai != 0 || !res) {
        return (PaceResult){0, NULL, pace_string_new(gai_strerror(gai))};
    }
    pace_sock_t sock = PACE_INVALID_SOCK;
    int last_err = ECONNREFUSED;
    for (struct addrinfo* p = res; p != NULL; p = p->ai_next) {
        sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == PACE_INVALID_SOCK) {
            last_err = pace_net_last_err();
            continue;
        }
        pace_net_set_nonblocking(sock);
        int rc = connect(sock, p->ai_addr, (int)p->ai_addrlen);
        if (rc == 0) {
            break;
        }
        int err = pace_net_last_err();
        if (pace_net_is_wouldblock(err)) {
            int ready = pace_net_wait_ready(sock, 1, timeout_ms);
            if (ready > 0) {
                int so_err = 0;
                socklen_t len = sizeof(so_err);
                getsockopt(sock, SOL_SOCKET, SO_ERROR, (char*)&so_err, &len);
                if (so_err == 0) {
                    break;
                }
                last_err = so_err;
            } else if (ready == 0) {
                last_err = ETIMEDOUT;
            } else {
                last_err = pace_net_last_err();
            }
        } else {
            last_err = err;
        }
        pace_close_sock(sock);
        sock = PACE_INVALID_SOCK;
    }
    freeaddrinfo(res);
    if (sock == PACE_INVALID_SOCK) {
        return pace_net_err_str("TCP connect failed", last_err);
    }
    return (PaceResult){1, (void*)(intptr_t)sock, NULL};
}

PaceResult pace_net_tcp_listen(struct PaceString* host, int64_t port, int64_t backlog) {
    pace_net_init_once();
    if (!host || !host->data || port < 0 || port > 65535) {
        return (PaceResult){0, NULL, pace_string_new("Invalid host or port")};
    }
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%lld", (long long)port);
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_flags = AI_PASSIVE;
    struct addrinfo* res = NULL;
    const char* bind_host = host->length > 0 ? host->data : NULL;
    int gai = getaddrinfo(bind_host, port_str, &hints, &res);
    if (gai != 0 || !res) {
        return (PaceResult){0, NULL, pace_string_new(gai_strerror(gai))};
    }
    pace_sock_t sock = PACE_INVALID_SOCK;
    int last_err = EADDRINUSE;
    for (struct addrinfo* p = res; p != NULL; p = p->ai_next) {
        sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == PACE_INVALID_SOCK) {
            last_err = pace_net_last_err();
            continue;
        }
        int yes = 1;
        setsockopt(sock, SOL_SOCKET, SO_REUSEADDR, (const char*)&yes, sizeof(yes));
        pace_net_set_nonblocking(sock);
        if (bind(sock, p->ai_addr, (int)p->ai_addrlen) == 0 &&
            listen(sock, (int)(backlog > 0 ? backlog : 128)) == 0) {
            break;
        }
        last_err = pace_net_last_err();
        pace_close_sock(sock);
        sock = PACE_INVALID_SOCK;
    }
    freeaddrinfo(res);
    if (sock == PACE_INVALID_SOCK) {
        return pace_net_err_str("TCP listen failed", last_err);
    }
    return (PaceResult){1, (void*)(intptr_t)sock, NULL};
}

PaceResult pace_net_tcp_accept(int64_t listener_fd, int64_t timeout_ms) {
    pace_sock_t lfd = (pace_sock_t)listener_fd;
    for (;;) {
        pace_sock_t cfd = accept(lfd, NULL, NULL);
        if (cfd != PACE_INVALID_SOCK) {
            pace_net_set_nonblocking(cfd);
            return (PaceResult){1, (void*)(intptr_t)cfd, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            return pace_net_err_str("TCP accept failed", err);
        }
        int ready = pace_net_wait_ready(lfd, 0, timeout_ms);
        if (ready == 0) {
            return (PaceResult){0, NULL, pace_string_new("TCP accept timed out")};
        }
        if (ready < 0) {
            return pace_net_err_str("TCP accept poll failed", pace_net_last_err());
        }
    }
}

PaceResult pace_net_local_port(int64_t fd) {
    struct sockaddr_storage addr;
    socklen_t len = sizeof(addr);
    if (getsockname((pace_sock_t)fd, (struct sockaddr*)&addr, &len) != 0) {
        return pace_net_err_str("getsockname failed", pace_net_last_err());
    }
    int port = 0;
    if (addr.ss_family == AF_INET) {
        port = ntohs(((struct sockaddr_in*)&addr)->sin_port);
    } else if (addr.ss_family == AF_INET6) {
        port = ntohs(((struct sockaddr_in6*)&addr)->sin6_port);
    }
    return (PaceResult){1, (void*)(intptr_t)port, NULL};
}

PaceResult pace_net_send(int64_t fd, struct PaceString* data) {
    if (!data || !data->data || data->length == 0) {
        return (PaceResult){1, (void*)(intptr_t)0, NULL};
    }
    pace_sock_t sock = (pace_sock_t)fd;
    for (;;) {
#ifdef _WIN32
        int n = send(sock, data->data, pace_net_clamp_win_len(data->length), 0);
#else
        ssize_t n = send(sock, data->data, data->length, MSG_NOSIGNAL);
#endif
        if (n >= 0) {
            return (PaceResult){1, (void*)(intptr_t)n, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            return pace_net_err_str("Socket send failed", err);
        }
        int ready = pace_net_wait_ready(sock, 1, 10000);
        if (ready == 0) {
            return (PaceResult){0, NULL, pace_string_new("Socket send timed out")};
        }
        if (ready < 0) {
            return pace_net_err_str("Socket send poll failed", pace_net_last_err());
        }
    }
}

PaceResult pace_net_send_bytes(int64_t fd, PaceList* bytes) {
    if (!bytes) {
        return (PaceResult){1, (void*)(intptr_t)0, NULL};
    }
    int64_t len = pace_list_len(bytes);
    if (len <= 0) {
        return (PaceResult){1, (void*)(intptr_t)0, NULL};
    }
    char* buf = (char*)mi_malloc((size_t)len);
    if (!buf) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    for (int64_t i = 0; i < len; i++) {
        buf[i] = (char)(unsigned char)((intptr_t)pace_list_get(bytes, i) & 0xFF);
    }
    pace_sock_t sock = (pace_sock_t)fd;
    for (;;) {
#ifdef _WIN32
        int n = send(sock, buf, pace_net_clamp_win_len((size_t)len), 0);
#else
        ssize_t n = send(sock, buf, (size_t)len, MSG_NOSIGNAL);
#endif
        if (n >= 0) {
            mi_free(buf);
            return (PaceResult){1, (void*)(intptr_t)n, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            mi_free(buf);
            return pace_net_err_str("Socket sendBytes failed", err);
        }
        int ready = pace_net_wait_ready(sock, 1, 10000);
        if (ready <= 0) {
            mi_free(buf);
            return (PaceResult){0, NULL, pace_string_new("Socket sendBytes timed out")};
        }
    }
}

PaceResult pace_net_recv(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    if (max_bytes <= 0) max_bytes = 4096;
    char* buf = (char*)mi_malloc((size_t)max_bytes + 1);
    if (!buf) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    pace_sock_t sock = (pace_sock_t)fd;
    for (;;) {
#ifdef _WIN32
        int n = recv(sock, buf, pace_net_clamp_win_len((size_t)max_bytes), 0);
#else
        ssize_t n = recv(sock, buf, (size_t)max_bytes, 0);
#endif
        if (n >= 0) {
            struct PaceString* s = pace_string_from_len(buf, (size_t)n);
            mi_free(buf);
            return (PaceResult){1, s, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            mi_free(buf);
            return pace_net_err_str("Socket recv failed", err);
        }
        int ready = pace_net_wait_ready(sock, 0, timeout_ms);
        if (ready == 0) {
            mi_free(buf);
            return (PaceResult){0, NULL, pace_string_new("Socket recv timed out")};
        }
        if (ready < 0) {
            mi_free(buf);
            return pace_net_err_str("Socket recv poll failed", pace_net_last_err());
        }
    }
}

PaceResult pace_net_recv_bytes(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    if (max_bytes <= 0) max_bytes = 4096;
    unsigned char* buf = (unsigned char*)mi_malloc((size_t)max_bytes);
    if (!buf) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    pace_sock_t sock = (pace_sock_t)fd;
    for (;;) {
#ifdef _WIN32
        int n = recv(sock, (char*)buf, pace_net_clamp_win_len((size_t)max_bytes), 0);
#else
        ssize_t n = recv(sock, (char*)buf, (size_t)max_bytes, 0);
#endif
        if (n >= 0) {
            PaceList* out = pace_list_new((size_t)(n > 4 ? n : 4), NULL);
            for (int i = 0; i < n; i++) {
                pace_list_push(out, (void*)(intptr_t)buf[i]);
            }
            mi_free(buf);
            return (PaceResult){1, out, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            mi_free(buf);
            return pace_net_err_str("Socket recvBytes failed", err);
        }
        int ready = pace_net_wait_ready(sock, 0, timeout_ms);
        if (ready == 0) {
            mi_free(buf);
            return (PaceResult){0, NULL, pace_string_new("Socket recvBytes timed out")};
        }
        if (ready < 0) {
            mi_free(buf);
            return pace_net_err_str("Socket recvBytes poll failed", pace_net_last_err());
        }
    }
}

void pace_net_close(int64_t fd) {
    if (fd >= 0) {
        pace_close_sock((pace_sock_t)fd);
    }
}

PaceResult pace_net_udp_bind(struct PaceString* host, int64_t port) {
    pace_net_init_once();
    if (!host || !host->data || port < 0 || port > 65535) {
        return (PaceResult){0, NULL, pace_string_new("Invalid host or port")};
    }
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%lld", (long long)port);
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_DGRAM;
    hints.ai_flags = AI_PASSIVE;
    struct addrinfo* res = NULL;
    const char* bind_host = host->length > 0 ? host->data : NULL;
    int gai = getaddrinfo(bind_host, port_str, &hints, &res);
    if (gai != 0 || !res) {
        return (PaceResult){0, NULL, pace_string_new(gai_strerror(gai))};
    }
    pace_sock_t sock = PACE_INVALID_SOCK;
    int last_err = EADDRINUSE;
    for (struct addrinfo* p = res; p != NULL; p = p->ai_next) {
        sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == PACE_INVALID_SOCK) {
            last_err = pace_net_last_err();
            continue;
        }
        pace_net_set_nonblocking(sock);
        if (bind(sock, p->ai_addr, (int)p->ai_addrlen) == 0) {
            break;
        }
        last_err = pace_net_last_err();
        pace_close_sock(sock);
        sock = PACE_INVALID_SOCK;
    }
    freeaddrinfo(res);
    if (sock == PACE_INVALID_SOCK) {
        return pace_net_err_str("UDP bind failed", last_err);
    }
    return (PaceResult){1, (void*)(intptr_t)sock, NULL};
}

PaceResult pace_net_udp_send_to(int64_t fd, struct PaceString* data, struct PaceString* host, int64_t port) {
    if (!data || !host || !host->data || port < 0 || port > 65535) {
        return (PaceResult){0, NULL, pace_string_new("Invalid UDP sendTo arguments")};
    }
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%lld", (long long)port);
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_DGRAM;
    struct addrinfo* res = NULL;
    int gai = getaddrinfo(host->data, port_str, &hints, &res);
    if (gai != 0 || !res) {
        return (PaceResult){0, NULL, pace_string_new(gai_strerror(gai))};
    }
#ifdef _WIN32
    int n = sendto(
        (pace_sock_t)fd,
        data->data ? data->data : "",
        pace_net_clamp_win_len(data->length),
        0,
        res->ai_addr,
        (int)res->ai_addrlen
    );
#else
    ssize_t n = sendto(
        (pace_sock_t)fd,
        data->data ? data->data : "",
        data->length,
        MSG_NOSIGNAL,
        res->ai_addr,
        res->ai_addrlen
    );
#endif
    int err = pace_net_last_err();
    freeaddrinfo(res);
    if (n < 0) {
        return pace_net_err_str("UDP sendTo failed", err);
    }
    return (PaceResult){1, (void*)(intptr_t)n, NULL};
}

PaceResult pace_net_udp_recv_from(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    if (max_bytes <= 0) max_bytes = 4096;
    char* buf = (char*)mi_malloc((size_t)max_bytes);
    if (!buf) {
        return (PaceResult){0, NULL, pace_string_new("Out of memory")};
    }
    pace_sock_t sock = (pace_sock_t)fd;
    struct sockaddr_storage src;
    socklen_t srclen = sizeof(src);
    for (;;) {
        srclen = sizeof(src);
#ifdef _WIN32
        int n = recvfrom(sock, buf, pace_net_clamp_win_len((size_t)max_bytes), 0, (struct sockaddr*)&src, &srclen);
#else
        ssize_t n = recvfrom(sock, buf, (size_t)max_bytes, 0, (struct sockaddr*)&src, &srclen);
#endif
        if (n >= 0) {
            char host_buf[1025] = {0};
            char port_buf[32] = {0};
            getnameinfo(
                (struct sockaddr*)&src,
                srclen,
                host_buf,
                sizeof(host_buf),
                port_buf,
                sizeof(port_buf),
                NI_NUMERICHOST | NI_NUMERICSERV
            );
            PaceList* out = pace_list_new(4, pace_release);
            struct PaceString* data_str = pace_string_from_len(buf, (size_t)n);
            struct PaceString* host_str = pace_string_new(host_buf);
            struct PaceString* port_str = pace_string_new(port_buf);
            pace_list_push(out, data_str);
            pace_list_push(out, host_str);
            pace_list_push(out, port_str);
            pace_release(data_str);
            pace_release(host_str);
            pace_release(port_str);
            mi_free(buf);
            return (PaceResult){1, out, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            mi_free(buf);
            return pace_net_err_str("UDP recvFrom failed", err);
        }
        int ready = pace_net_wait_ready(sock, 0, timeout_ms);
        if (ready == 0) {
            mi_free(buf);
            return (PaceResult){0, NULL, pace_string_new("UDP recvFrom timed out")};
        }
        if (ready < 0) {
            mi_free(buf);
            return pace_net_err_str("UDP recvFrom poll failed", pace_net_last_err());
        }
    }
}

PaceResult pace_net_resolve(struct PaceString* host) {
    pace_net_init_once();
    if (!host || !host->data || host->data[0] == '\0') {
        return (PaceResult){0, NULL, pace_string_new("Invalid host for DNS resolution")};
    }
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo* res = NULL;
    int gai = getaddrinfo(host->data, NULL, &hints, &res);
    if (gai != 0 || !res) {
        return (PaceResult){0, NULL, pace_string_new(gai_strerror(gai))};
    }
    PaceList* out = pace_list_new(4, pace_release);
    for (struct addrinfo* p = res; p != NULL; p = p->ai_next) {
        char addr_buf[1025] = {0};
        if (getnameinfo(
                p->ai_addr,
                (socklen_t)p->ai_addrlen,
                addr_buf,
                sizeof(addr_buf),
                NULL,
                0,
                NI_NUMERICHOST
            ) == 0) {
            struct PaceString* s = pace_string_new(addr_buf);
            if (pace_list_contains_str(out, s)) {
                pace_release(s);
            } else {
                pace_list_push(out, s);
                pace_release(s);
            }
        }
    }
    freeaddrinfo(res);
    return (PaceResult){1, out, NULL};
}

PaceResult pace_net_tcp_set_nodelay(int64_t fd, int64_t enabled) {
    int flag = enabled ? 1 : 0;
    if (setsockopt((pace_sock_t)fd, IPPROTO_TCP, TCP_NODELAY, (const char*)&flag, sizeof(flag)) != 0) {
        return pace_net_err_str("setsockopt TCP_NODELAY failed", pace_net_last_err());
    }
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_net_peer_addr(int64_t fd) {
    struct sockaddr_storage addr;
    socklen_t len = sizeof(addr);
    if (getpeername((pace_sock_t)fd, (struct sockaddr*)&addr, &len) != 0) {
        return pace_net_err_str("getpeername failed", pace_net_last_err());
    }
    char host_buf[1025] = {0};
    char port_buf[32] = {0};
    if (getnameinfo(
            (struct sockaddr*)&addr,
            len,
            host_buf,
            sizeof(host_buf),
            port_buf,
            sizeof(port_buf),
            NI_NUMERICHOST | NI_NUMERICSERV
        ) != 0) {
        return pace_net_err_str("getnameinfo failed", pace_net_last_err());
    }
    char out[1088];
    if (addr.ss_family == AF_INET6) {
        snprintf(out, sizeof(out), "[%s]:%s", host_buf, port_buf);
    } else {
        snprintf(out, sizeof(out), "%s:%s", host_buf, port_buf);
    }
    return (PaceResult){1, pace_string_new(out), NULL};
}

PaceResult pace_net_tcp_shutdown(int64_t fd, int64_t mode) {
#ifdef _WIN32
    int how = (mode == 0) ? SD_RECEIVE : (mode == 1) ? SD_SEND : (mode == 2) ? SD_BOTH : -1;
#else
    int how = (mode == 0) ? SHUT_RD : (mode == 1) ? SHUT_WR : (mode == 2) ? SHUT_RDWR : -1;
#endif
    if (how < 0) {
        return (PaceResult){0, NULL, pace_string_new("Invalid shutdown mode (expected 'read', 'write', or 'both')")};
    }
    if (shutdown((pace_sock_t)fd, how) != 0) {
        return pace_net_err_str("shutdown failed", pace_net_last_err());
    }
    return (PaceResult){1, NULL, NULL};
}

PaceResult pace_net_udp_set_broadcast(int64_t fd, int64_t enabled) {
    int flag = enabled ? 1 : 0;
    if (setsockopt((pace_sock_t)fd, SOL_SOCKET, SO_BROADCAST, (const char*)&flag, sizeof(flag)) != 0) {
        return pace_net_err_str("setsockopt SO_BROADCAST failed", pace_net_last_err());
    }
    return (PaceResult){1, NULL, NULL};
}

static PaceResult pace_net_udp_multicast_op(
    int64_t fd,
    struct PaceString* group,
    struct PaceString* iface,
    int join
) {
    if (!group || !group->data || group->data[0] == '\0') {
        return (PaceResult){0, NULL, pace_string_new("Invalid multicast group address")};
    }
    struct ip_mreq mreq;
    memset(&mreq, 0, sizeof(mreq));
    if (inet_pton(AF_INET, group->data, &mreq.imr_multiaddr) == 1) {
        if (iface && iface->data && iface->data[0] != '\0') {
            if (inet_pton(AF_INET, iface->data, &mreq.imr_interface) != 1) {
                return (PaceResult){0, NULL, pace_string_new("Invalid IPv4 multicast interface address")};
            }
        } else {
            mreq.imr_interface.s_addr = htonl(INADDR_ANY);
        }
        int opt = join ? IP_ADD_MEMBERSHIP : IP_DROP_MEMBERSHIP;
        if (setsockopt((pace_sock_t)fd, IPPROTO_IP, opt, (const char*)&mreq, sizeof(mreq)) != 0) {
            return pace_net_err_str(join ? "joinMulticast failed" : "leaveMulticast failed", pace_net_last_err());
        }
        return (PaceResult){1, NULL, NULL};
    }
    struct ipv6_mreq mreq6;
    memset(&mreq6, 0, sizeof(mreq6));
    if (inet_pton(AF_INET6, group->data, &mreq6.ipv6mr_multiaddr) == 1) {
        mreq6.ipv6mr_interface = 0;
        int opt = join ? IPV6_JOIN_GROUP : IPV6_LEAVE_GROUP;
        if (setsockopt((pace_sock_t)fd, IPPROTO_IPV6, opt, (const char*)&mreq6, sizeof(mreq6)) != 0) {
            return pace_net_err_str(join ? "joinMulticast failed" : "leaveMulticast failed", pace_net_last_err());
        }
        return (PaceResult){1, NULL, NULL};
    }
    return (PaceResult){0, NULL, pace_string_new("Invalid multicast group address")};
}

PaceResult pace_net_udp_join_multicast(int64_t fd, struct PaceString* group, struct PaceString* iface) {
    return pace_net_udp_multicast_op(fd, group, iface, 1);
}

PaceResult pace_net_udp_leave_multicast(int64_t fd, struct PaceString* group, struct PaceString* iface) {
    return pace_net_udp_multicast_op(fd, group, iface, 0);
}

static uint32_t pace_sha1_rotl(uint32_t x, int n) {
    return (x << n) | (x >> (32 - n));
}

static void pace_sha1_raw(const uint8_t* data, size_t len, uint8_t out[20]) {
    uint32_t h0 = 0x67452301u;
    uint32_t h1 = 0xEFCDAB89u;
    uint32_t h2 = 0x98BADCFEu;
    uint32_t h3 = 0x10325476u;
    uint32_t h4 = 0xC3D2E1F0u;

    size_t padded_len = ((len + 8) / 64 + 1) * 64;
    uint8_t* msg = (uint8_t*)mi_calloc(1, padded_len);
    if (!msg) return;
    if (len > 0) memcpy(msg, data, len);
    msg[len] = 0x80;
    uint64_t bit_len = (uint64_t)len * 8u;
    for (int i = 0; i < 8; i++) {
        msg[padded_len - 1 - i] = (uint8_t)((bit_len >> (i * 8)) & 0xFFu);
    }

    for (size_t offset = 0; offset < padded_len; offset += 64) {
        uint32_t w[80];
        for (int i = 0; i < 16; i++) {
            const uint8_t* p = msg + offset + i * 4;
            w[i] = ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | (uint32_t)p[3];
        }
        for (int i = 16; i < 80; i++) {
            w[i] = pace_sha1_rotl(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
        }
        uint32_t a = h0, b = h1, c = h2, d = h3, e = h4;
        for (int i = 0; i < 80; i++) {
            uint32_t f, k;
            if (i < 20) {
                f = (b & c) | ((~b) & d);
                k = 0x5A827999u;
            } else if (i < 40) {
                f = b ^ c ^ d;
                k = 0x6ED9EBA1u;
            } else if (i < 60) {
                f = (b & c) | (b & d) | (c & d);
                k = 0x8F1BBCDCu;
            } else {
                f = b ^ c ^ d;
                k = 0xCA62C1D6u;
            }
            uint32_t temp = pace_sha1_rotl(a, 5) + f + e + k + w[i];
            e = d;
            d = c;
            c = pace_sha1_rotl(b, 30);
            b = a;
            a = temp;
        }
        h0 += a;
        h1 += b;
        h2 += c;
        h3 += d;
        h4 += e;
    }
    mi_free(msg);
    uint32_t hs[5] = {h0, h1, h2, h3, h4};
    for (int i = 0; i < 5; i++) {
        out[i * 4 + 0] = (uint8_t)((hs[i] >> 24) & 0xFFu);
        out[i * 4 + 1] = (uint8_t)((hs[i] >> 16) & 0xFFu);
        out[i * 4 + 2] = (uint8_t)((hs[i] >> 8) & 0xFFu);
        out[i * 4 + 3] = (uint8_t)(hs[i] & 0xFFu);
    }
}

struct PaceString* pace_ws_accept_key(struct PaceString* key) {
    static const char* guid = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
    static const char* b64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    size_t klen = (key && key->data) ? key->length : 0;
    size_t glen = 36;
    size_t total = klen + glen;
    uint8_t* combined = (uint8_t*)mi_malloc(total);
    if (!combined) return pace_string_new("");
    if (klen > 0) memcpy(combined, key->data, klen);
    memcpy(combined + klen, guid, glen);

    uint8_t digest[20] = {0};
    pace_sha1_raw(combined, total, digest);
    mi_free(combined);

    char out[32];
    size_t oi = 0;
    for (size_t i = 0; i < 20; i += 3) {
        uint32_t b0 = digest[i];
        uint32_t b1 = (i + 1 < 20) ? digest[i + 1] : 0;
        uint32_t b2 = (i + 2 < 20) ? digest[i + 2] : 0;
        uint32_t triple = (b0 << 16) | (b1 << 8) | b2;
        out[oi++] = b64[(triple >> 18) & 0x3Fu];
        out[oi++] = b64[(triple >> 12) & 0x3Fu];
        out[oi++] = (i + 1 < 20) ? b64[(triple >> 6) & 0x3Fu] : '=';
        out[oi++] = (i + 2 < 20) ? b64[triple & 0x3Fu] : '=';
    }
    out[oi] = '\0';
    return pace_string_new(out);
}
