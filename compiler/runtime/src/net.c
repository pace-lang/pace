#if !defined(_WIN32) && !defined(__APPLE__)
#define _POSIX_C_SOURCE 200809L
#endif

#include <errno.h>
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
        int n = (int)send(sock, data->data, (int)data->length, 0);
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
        int n = (int)send(sock, buf, (int)len, 0);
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
        int n = (int)recv(sock, buf, (int)max_bytes, 0);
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
        int n = (int)recv(sock, (char*)buf, (int)max_bytes, 0);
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
    int n = (int)sendto(
        (pace_sock_t)fd,
        data->data ? data->data : "",
        (int)data->length,
        0,
        res->ai_addr,
        (int)res->ai_addrlen
    );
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
        int n = (int)recvfrom(sock, buf, (int)max_bytes, 0, (struct sockaddr*)&src, &srclen);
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
            pace_list_push(out, pace_string_from_len(buf, (size_t)n));
            pace_list_push(out, pace_string_new(host_buf));
            pace_list_push(out, pace_string_new(port_buf));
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
