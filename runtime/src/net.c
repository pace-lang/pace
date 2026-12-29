#if !defined(_WIN32) && !defined(__APPLE__)
#define _POSIX_C_SOURCE 200809L
#define _DEFAULT_SOURCE
#ifdef __linux__
#define _GNU_SOURCE
#endif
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
#include <sys/uio.h>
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

#ifdef _WIN32
static INIT_ONCE pace_net_init_flag = INIT_ONCE_STATIC_INIT;

static BOOL CALLBACK pace_net_init_cb(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once;
    (void)param;
    (void)ctx;
    WSADATA wsa;
    return WSAStartup(MAKEWORD(2, 2), &wsa) == 0 ? TRUE : FALSE;
}
#endif

static void pace_net_init_once(void) {
#ifdef _WIN32
    InitOnceExecuteOnce(&pace_net_init_flag, pace_net_init_cb, NULL, NULL);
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
    char err_buf[192];
    char buf[256];
    snprintf(buf, sizeof(buf), "%s: %s", prefix, pace_strerror_buf(err, err_buf, sizeof(err_buf)));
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
                wait = -1;
            } else {
                int64_t elapsed = pace_time_monotonic_ms() - start;
                int64_t rem = timeout_ms - elapsed;
                if (rem <= 0) return 0;
                wait = rem > (int64_t)INT_MAX ? INT_MAX : (int)rem;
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
                wait = -1;
            } else {
                int64_t elapsed = pace_time_monotonic_ms() - start;
                int64_t rem = timeout_ms - elapsed;
                if (rem <= 0) return 0;
                wait = rem > (int64_t)INT_MAX ? INT_MAX : (int)rem;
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
            int64_t rem = -1;
            if (timeout_ms >= 0) {
                int64_t elapsed = pace_time_monotonic_ms() - start;
                rem = timeout_ms - elapsed;
                if (rem <= 0) return 0;
            }
            int io_res = pace_fiber_wait_io((intptr_t)fd, for_write, rem);
            if (io_res != 1) {
                if (io_res < 0) {
#ifdef _WIN32
                    WSASetLastError(WSAENOTSOCK);
#else
                    errno = EBADF;
#endif
                }
                return io_res;
            }
        }
    }
}

int pace_net_wait_fd(int64_t fd, int write_ready, int64_t timeout_ms) {
    return pace_net_wait_ready((pace_sock_t)fd, write_ready, timeout_ms);
}

typedef struct PaceGaiReq {
    char* host;
    char* port;
    struct addrinfo hints;
    struct addrinfo* res;
    int gai;
} PaceGaiReq;

static void pace_gai_worker(void* arg) {
    PaceGaiReq* req = (PaceGaiReq*)arg;
    req->gai = getaddrinfo(req->host, req->port, &req->hints, &req->res);
}

static void pace_gai_cleanup(void* arg) {
    PaceGaiReq* req = (PaceGaiReq*)arg;
    if (req->res) freeaddrinfo(req->res);
    if (req->host) mi_free(req->host);
    if (req->port) mi_free(req->port);
    mi_free(req);
}

static int pace_net_getaddrinfo_async(
    const char* host,
    const char* port,
    const struct addrinfo* hints,
    struct addrinfo** out_res,
    int* out_gai,
    int64_t timeout_ms
) {
    if (!pace_in_fiber()) {
        *out_gai = getaddrinfo(host, port, hints, out_res);
        return 1;
    }
    PaceGaiReq* req = (PaceGaiReq*)mi_calloc(1, sizeof(PaceGaiReq));
    if (!req) {
        *out_gai = EAI_MEMORY;
        *out_res = NULL;
        return 1;
    }
    if (host) {
        size_t hlen = strlen(host);
        req->host = (char*)mi_malloc(hlen + 1);
        if (req->host) memcpy(req->host, host, hlen + 1);
    }
    if (port) {
        size_t plen = strlen(port);
        req->port = (char*)mi_malloc(plen + 1);
        if (req->port) memcpy(req->port, port, plen + 1);
    }
    req->hints = *hints;
    int completed = pace_fiber_run_blocking(pace_gai_worker, pace_gai_cleanup, req, timeout_ms);
    if (!completed) {
        *out_res = NULL;
        *out_gai = EAI_AGAIN;
        return 0;
    }
    *out_res = req->res;
    *out_gai = req->gai;
    req->res = NULL;
    pace_gai_cleanup(req);
    return 1;
}

/* RFC 8305 Happy Eyeballs (dual-stack IPv6/IPv4 racing) connect helper. */
PaceResult pace_net_tcp_connect(struct PaceString* host, int64_t port, int64_t timeout_ms) {
    pace_net_init_once();
    if (!host || !host->data || port < 0 || port > 65535) {
        return (PaceResult){0, NULL, pace_string_new("Invalid host or port")};
    }
    int64_t start = pace_time_monotonic_ms();
    char port_str[16];
    snprintf(port_str, sizeof(port_str), "%lld", (long long)port);
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    struct addrinfo* res = NULL;
    int gai = 0;
    if (!pace_net_getaddrinfo_async(host->data, port_str, &hints, &res, &gai, timeout_ms)) {
        return pace_net_err_str("TCP connect failed", ETIMEDOUT);
    }
    if (gai != 0 || !res) {
        return (PaceResult){0, NULL, pace_string_new(gai_strerror(gai))};
    }

    /* Interleave IPv6 and IPv4 candidates per RFC 8305 Section 4. */
    struct addrinfo* v6[32];
    struct addrinfo* v4[32];
    struct addrinfo* other[16];
    size_t n6 = 0, n4 = 0, no = 0;
    for (struct addrinfo* p = res; p != NULL; p = p->ai_next) {
        if (p->ai_family == AF_INET6 && n6 < 32) {
            v6[n6++] = p;
        } else if (p->ai_family == AF_INET && n4 < 32) {
            v4[n4++] = p;
        } else if (no < 16) {
            other[no++] = p;
        }
    }
    struct addrinfo* candidates[80];
    size_t total = 0;
    size_t i6 = 0, i4 = 0;
    while (i6 < n6 || i4 < n4) {
        if (i6 < n6) candidates[total++] = v6[i6++];
        if (i4 < n4) candidates[total++] = v4[i4++];
    }
    for (size_t k = 0; k < no; k++) {
        candidates[total++] = other[k];
    }

    pace_sock_t winner = PACE_INVALID_SOCK;
    int last_err = ECONNREFUSED;

    /* Fast single-address path uses cooperative fiber I/O wait directly. */
    if (total == 1) {
        struct addrinfo* p = candidates[0];
        int64_t rem = timeout_ms;
        if (timeout_ms >= 0) {
            rem = timeout_ms - (pace_time_monotonic_ms() - start);
            if (rem <= 0) {
                freeaddrinfo(res);
                return pace_net_err_str("TCP connect failed", ETIMEDOUT);
            }
        }
        pace_sock_t sock = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
        if (sock == PACE_INVALID_SOCK) {
            last_err = pace_net_last_err();
        } else {
            pace_net_set_nonblocking(sock);
            int rc = connect(sock, p->ai_addr, (int)p->ai_addrlen);
            if (rc == 0) {
                winner = sock;
            } else {
                int err = pace_net_last_err();
                if (pace_net_is_wouldblock(err)) {
                    int ready = pace_net_wait_ready(sock, 1, rem);
                    if (ready > 0) {
                        int so_err = 0;
                        socklen_t len = sizeof(so_err);
                        getsockopt(sock, SOL_SOCKET, SO_ERROR, (char*)&so_err, &len);
                        if (so_err == 0) {
                            winner = sock;
                        } else {
                            last_err = so_err;
                        }
                    } else if (ready == 0) {
                        last_err = ETIMEDOUT;
                    } else {
                        last_err = pace_net_last_err();
                    }
                } else {
                    last_err = err;
                }
                if (winner == PACE_INVALID_SOCK) {
                    pace_close_sock(sock);
                }
            }
        }
        freeaddrinfo(res);
        if (winner == PACE_INVALID_SOCK) {
            return pace_net_err_str("TCP connect failed", last_err);
        }
        return (PaceResult){1, (void*)(intptr_t)winner, NULL};
    }

    /* Happy Eyeballs multi-address race with 250ms connection attempt delay. */
    enum { HE_MAX_INFLIGHT = 16, HE_DELAY_MS = 250 };
    pace_sock_t inflight_fds[HE_MAX_INFLIGHT];
#ifdef _WIN32
    WSAPOLLFD pfds[HE_MAX_INFLIGHT];
#else
    struct pollfd pfds[HE_MAX_INFLIGHT];
#endif
    size_t inflight = 0;
    size_t next_idx = 0;
    int64_t last_launch_ms = 0;
    int in_fiber = pace_in_fiber();

    while (winner == PACE_INVALID_SOCK && (next_idx < total || inflight > 0)) {
        int64_t now = pace_time_monotonic_ms();
        if (timeout_ms >= 0 && now - start >= timeout_ms) {
            last_err = ETIMEDOUT;
            break;
        }

        /* Start next candidate if none in flight, or stagger delay elapsed. */
        while (next_idx < total && inflight < HE_MAX_INFLIGHT &&
               (inflight == 0 || (now - last_launch_ms) >= HE_DELAY_MS)) {
            struct addrinfo* p = candidates[next_idx++];
            pace_sock_t s = socket(p->ai_family, p->ai_socktype, p->ai_protocol);
            if (s == PACE_INVALID_SOCK) {
                last_err = pace_net_last_err();
                continue;
            }
            pace_net_set_nonblocking(s);
            int rc = connect(s, p->ai_addr, (int)p->ai_addrlen);
            if (rc == 0) {
                winner = s;
                break;
            }
            int err = pace_net_last_err();
            if (pace_net_is_wouldblock(err)) {
                inflight_fds[inflight++] = s;
                last_launch_ms = pace_time_monotonic_ms();
                break;
            }
            last_err = err;
            pace_close_sock(s);
        }

        if (winner != PACE_INVALID_SOCK || inflight == 0) {
            continue;
        }

        int64_t wait_ms = -1;
        now = pace_time_monotonic_ms();
        if (timeout_ms >= 0) {
            int64_t rem = timeout_ms - (now - start);
            if (rem <= 0) {
                last_err = ETIMEDOUT;
                break;
            }
            wait_ms = rem;
        }
        if (next_idx < total && inflight < HE_MAX_INFLIGHT) {
            int64_t delay_rem = HE_DELAY_MS - (now - last_launch_ms);
            if (delay_rem < 0) delay_rem = 0;
            if (wait_ms < 0 || delay_rem < wait_ms) {
                wait_ms = delay_rem;
            }
        }
        if (in_fiber && (wait_ms < 0 || wait_ms > 5)) {
            wait_ms = 0;
        }

        for (size_t k = 0; k < inflight; k++) {
            pfds[k].fd = inflight_fds[k];
            pfds[k].events = POLLOUT;
            pfds[k].revents = 0;
        }
        int poll_wait = wait_ms < 0 ? -1 : (wait_ms > (int64_t)INT_MAX ? INT_MAX : (int)wait_ms);
#ifdef _WIN32
        int prc = WSAPoll(pfds, (ULONG)inflight, poll_wait);
#else
        int prc = poll(pfds, (nfds_t)inflight, poll_wait);
#endif
        if (prc > 0) {
            size_t k = 0;
            while (k < inflight) {
                if (pfds[k].revents & (POLLOUT | POLLERR | POLLHUP | POLLNVAL)) {
                    int so_err = 0;
                    socklen_t len = sizeof(so_err);
                    if (getsockopt(inflight_fds[k], SOL_SOCKET, SO_ERROR, (char*)&so_err, &len) == 0 && so_err == 0) {
                        winner = inflight_fds[k];
                        inflight_fds[k] = PACE_INVALID_SOCK;
                        break;
                    }
                    last_err = so_err != 0 ? so_err : pace_net_last_err();
                    pace_close_sock(inflight_fds[k]);
                    inflight--;
                    inflight_fds[k] = inflight_fds[inflight];
                    pfds[k] = pfds[inflight];
                    continue;
                }
                k++;
            }
        } else if (prc == 0 && in_fiber) {
            if (inflight == 1) {
                pace_fiber_wait_io((intptr_t)inflight_fds[0], 1, 10);
            } else {
                pace_time_sleep_ms(1);
            }
        } else if (prc < 0) {
            int err = pace_net_last_err();
            if (err != EINTR) {
                last_err = err;
                break;
            }
        }
    }

    for (size_t k = 0; k < inflight; k++) {
        if (inflight_fds[k] != PACE_INVALID_SOCK) {
            pace_close_sock(inflight_fds[k]);
        }
    }
    freeaddrinfo(res);
    if (winner == PACE_INVALID_SOCK) {
        return pace_net_err_str("TCP connect failed", last_err);
    }
    return (PaceResult){1, (void*)(intptr_t)winner, NULL};
}

static PaceResult pace_net_tcp_listen_impl(struct PaceString* host, int64_t port, int64_t backlog, int reuse_port) {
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
#ifdef SO_REUSEPORT
        if (reuse_port) {
            setsockopt(sock, SOL_SOCKET, SO_REUSEPORT, (const char*)&yes, sizeof(yes));
        }
#else
        (void)reuse_port;
#endif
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

PaceResult pace_net_tcp_listen(struct PaceString* host, int64_t port, int64_t backlog) {
    return pace_net_tcp_listen_impl(host, port, backlog, 0);
}

PaceResult pace_net_tcp_listen_reuseport(struct PaceString* host, int64_t port, int64_t backlog) {
    return pace_net_tcp_listen_impl(host, port, backlog, 1);
}

PaceResult pace_net_tcp_accept(int64_t listener_fd, int64_t timeout_ms) {
    pace_sock_t lfd = (pace_sock_t)listener_fd;
    for (;;) {
#ifdef __linux__
        pace_sock_t cfd = accept4(lfd, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
        if (cfd != PACE_INVALID_SOCK) {
            return (PaceResult){1, (void*)(intptr_t)cfd, NULL};
        }
#else
        pace_sock_t cfd = accept(lfd, NULL, NULL);
        if (cfd != PACE_INVALID_SOCK) {
            pace_net_set_nonblocking(cfd);
#ifndef _WIN32
            fcntl(cfd, F_SETFD, FD_CLOEXEC);
#endif
            return (PaceResult){1, (void*)(intptr_t)cfd, NULL};
        }
#endif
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

PaceResult pace_net_send_bytes(int64_t fd, PaceBytes* bytes) {
    if (!bytes) {
        return (PaceResult){1, (void*)(intptr_t)0, NULL};
    }
    int64_t len = pace_bytes_len(bytes);
    const char* buf = (const char*)pace_bytes_data(bytes);
    if (len <= 0 || !buf) {
        return (PaceResult){1, (void*)(intptr_t)0, NULL};
    }
    pace_sock_t sock = (pace_sock_t)fd;
    for (;;) {
#ifdef _WIN32
        int n = send(sock, buf, pace_net_clamp_win_len((size_t)len), 0);
#else
        ssize_t n = send(sock, buf, (size_t)len, MSG_NOSIGNAL);
#endif
        if (n >= 0) {
            return (PaceResult){1, (void*)(intptr_t)n, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            return pace_net_err_str("Socket sendBytes failed", err);
        }
        int ready = pace_net_wait_ready(sock, 1, 10000);
        if (ready <= 0) {
            return (PaceResult){0, NULL, pace_string_new("Socket sendBytes timed out")};
        }
    }
}

#ifdef _WIN32
static PaceResult pace_net_send_all_wsabufs(pace_sock_t sock, WSABUF* bufs, size_t count) {
    size_t idx = 0;
    while (idx < count) {
        if (bufs[idx].len == 0) {
            idx++;
            continue;
        }
        DWORD batch = (DWORD)((count - idx) > 1024 ? 1024 : (count - idx));
        DWORD sent = 0;
        int rc = WSASend(sock, bufs + idx, batch, &sent, 0, NULL, NULL);
        if (rc == 0) {
            if (sent == 0) {
                return (PaceResult){0, NULL, pace_string_new("Socket sendAllVec wrote 0 bytes")};
            }
            size_t rem = (size_t)sent;
            while (idx < count && rem > 0) {
                if (rem >= (size_t)bufs[idx].len) {
                    rem -= (size_t)bufs[idx].len;
                    bufs[idx].len = 0;
                    idx++;
                } else {
                    bufs[idx].buf += rem;
                    bufs[idx].len -= (ULONG)rem;
                    rem = 0;
                }
            }
            continue;
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            return pace_net_err_str("Socket sendAllVec failed", err);
        }
        int ready = pace_net_wait_ready(sock, 1, 10000);
        if (ready == 0) {
            return (PaceResult){0, NULL, pace_string_new("Socket sendAllVec timed out")};
        }
        if (ready < 0) {
            return pace_net_err_str("Socket sendAllVec poll failed", pace_net_last_err());
        }
    }
    return (PaceResult){1, NULL, NULL};
}
#else
#ifndef IOV_MAX
#define IOV_MAX 1024
#endif
static PaceResult pace_net_send_all_iovecs(pace_sock_t sock, struct iovec* iov, size_t count) {
    size_t idx = 0;
    while (idx < count) {
        if (iov[idx].iov_len == 0) {
            idx++;
            continue;
        }
        size_t batch = count - idx;
        if (batch > (size_t)IOV_MAX) {
            batch = (size_t)IOV_MAX;
        }
        struct msghdr msg;
        memset(&msg, 0, sizeof(msg));
        msg.msg_iov = iov + idx;
        msg.msg_iovlen = batch;
        ssize_t n = sendmsg(sock, &msg, MSG_NOSIGNAL);
        if (n > 0) {
            size_t rem = (size_t)n;
            while (idx < count && rem > 0) {
                if (rem >= iov[idx].iov_len) {
                    rem -= iov[idx].iov_len;
                    iov[idx].iov_len = 0;
                    idx++;
                } else {
                    iov[idx].iov_base = (char*)iov[idx].iov_base + rem;
                    iov[idx].iov_len -= rem;
                    rem = 0;
                }
            }
            continue;
        }
        if (n == 0) {
            return (PaceResult){0, NULL, pace_string_new("Socket sendAllVec wrote 0 bytes")};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            return pace_net_err_str("Socket sendAllVec failed", err);
        }
        int ready = pace_net_wait_ready(sock, 1, 10000);
        if (ready == 0) {
            return (PaceResult){0, NULL, pace_string_new("Socket sendAllVec timed out")};
        }
        if (ready < 0) {
            return pace_net_err_str("Socket sendAllVec poll failed", pace_net_last_err());
        }
    }
    return (PaceResult){1, NULL, NULL};
}
#endif

PaceResult pace_net_send_all_pair(int64_t fd, struct PaceString* first, struct PaceString* second) {
    pace_sock_t sock = (pace_sock_t)fd;
    size_t count = 0;
#ifdef _WIN32
    WSABUF bufs[2];
    if (first && first->data && first->length > 0) {
        size_t off = 0;
        while (off < first->length) {
            int chunk = pace_net_clamp_win_len(first->length - off);
            if (chunk <= 0) break;
            if (count == 2) {
                PaceResult r = pace_net_send_all_wsabufs(sock, bufs, count);
                if (!r.is_ok) return r;
                count = 0;
            }
            bufs[count].buf = (CHAR*)(first->data + off);
            bufs[count].len = (ULONG)chunk;
            count++;
            off += (size_t)chunk;
        }
    }
    if (second && second->data && second->length > 0) {
        size_t off = 0;
        while (off < second->length) {
            int chunk = pace_net_clamp_win_len(second->length - off);
            if (chunk <= 0) break;
            if (count == 2) {
                PaceResult r = pace_net_send_all_wsabufs(sock, bufs, count);
                if (!r.is_ok) return r;
                count = 0;
            }
            bufs[count].buf = (CHAR*)(second->data + off);
            bufs[count].len = (ULONG)chunk;
            count++;
            off += (size_t)chunk;
        }
    }
    if (count == 0) return (PaceResult){1, NULL, NULL};
    return pace_net_send_all_wsabufs(sock, bufs, count);
#else
    struct iovec iov[2];
    if (first && first->data && first->length > 0) {
        iov[count].iov_base = (void*)first->data;
        iov[count].iov_len = first->length;
        count++;
    }
    if (second && second->data && second->length > 0) {
        iov[count].iov_base = (void*)second->data;
        iov[count].iov_len = second->length;
        count++;
    }
    if (count == 0) return (PaceResult){1, NULL, NULL};
    return pace_net_send_all_iovecs(sock, iov, count);
#endif
}

PaceResult pace_net_send_all_vec(int64_t fd, PaceList* parts) {
    if (!parts) return (PaceResult){1, NULL, NULL};
    int64_t len = pace_list_len(parts);
    if (len <= 0) return (PaceResult){1, NULL, NULL};
    pace_sock_t sock = (pace_sock_t)fd;
    size_t cap = (size_t)len;
    size_t count = 0;
#ifdef _WIN32
    WSABUF stack_bufs[16];
    WSABUF* bufs = cap <= 16 ? stack_bufs : (WSABUF*)mi_malloc(cap * sizeof(WSABUF));
    if (!bufs) return (PaceResult){0, NULL, pace_string_new("Socket sendAllVec out of memory")};
    PaceResult res = {1, NULL, NULL};
    for (int64_t i = 0; i < len; i++) {
        struct PaceString* s = (struct PaceString*)pace_list_get(parts, i);
        if (!s || !s->data || s->length == 0) continue;
        size_t off = 0;
        while (off < s->length) {
            int chunk = pace_net_clamp_win_len(s->length - off);
            if (chunk <= 0) break;
            if (count == cap) {
                res = pace_net_send_all_wsabufs(sock, bufs, count);
                if (!res.is_ok) goto win_done;
                count = 0;
            }
            bufs[count].buf = (CHAR*)(s->data + off);
            bufs[count].len = (ULONG)chunk;
            count++;
            off += (size_t)chunk;
        }
    }
    if (count > 0) {
        res = pace_net_send_all_wsabufs(sock, bufs, count);
    }
win_done:
    if (bufs != stack_bufs) mi_free(bufs);
    return res;
#else
    struct iovec stack_iov[16];
    struct iovec* iov = cap <= 16 ? stack_iov : (struct iovec*)mi_malloc(cap * sizeof(struct iovec));
    if (!iov) return (PaceResult){0, NULL, pace_string_new("Socket sendAllVec out of memory")};
    for (int64_t i = 0; i < len; i++) {
        struct PaceString* s = (struct PaceString*)pace_list_get(parts, i);
        if (!s || !s->data || s->length == 0) continue;
        iov[count].iov_base = (void*)s->data;
        iov[count].iov_len = s->length;
        count++;
    }
    PaceResult res = count == 0
        ? (PaceResult){1, NULL, NULL}
        : pace_net_send_all_iovecs(sock, iov, count);
    if (iov != stack_iov) mi_free(iov);
    return res;
#endif
}

PaceResult pace_net_recv(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    if (max_bytes <= 0) max_bytes = 4096;
    char stack_buf[8192];
    char* buf = (max_bytes <= (int64_t)sizeof(stack_buf))
        ? stack_buf
        : (char*)mi_malloc((size_t)max_bytes);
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
            if (buf != stack_buf) mi_free(buf);
            return (PaceResult){1, s, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            if (buf != stack_buf) mi_free(buf);
            return pace_net_err_str("Socket recv failed", err);
        }
        int ready = pace_net_wait_ready(sock, 0, timeout_ms);
        if (ready == 0) {
            if (buf != stack_buf) mi_free(buf);
            return (PaceResult){0, NULL, pace_string_new("Socket recv timed out")};
        }
        if (ready < 0) {
            if (buf != stack_buf) mi_free(buf);
            return pace_net_err_str("Socket recv poll failed", pace_net_last_err());
        }
    }
}

PaceResult pace_net_recv_bytes(int64_t fd, int64_t max_bytes, int64_t timeout_ms) {
    if (max_bytes <= 0) max_bytes = 4096;
    unsigned char stack_buf[8192];
    PaceBytes* direct_out = NULL;
    unsigned char* buf = NULL;
    if (max_bytes <= (int64_t)sizeof(stack_buf)) {
        buf = stack_buf;
    } else {
        direct_out = pace_bytes_alloc_buf((size_t)max_bytes);
        buf = pace_bytes_raw_mut(direct_out);
    }
    pace_sock_t sock = (pace_sock_t)fd;
    for (;;) {
#ifdef _WIN32
        int n = recv(sock, (char*)buf, pace_net_clamp_win_len((size_t)max_bytes), 0);
#else
        ssize_t n = recv(sock, (char*)buf, (size_t)max_bytes, 0);
#endif
        if (n >= 0) {
            if (direct_out) {
                pace_bytes_set_len(direct_out, (size_t)n);
                return (PaceResult){1, direct_out, NULL};
            }
            PaceBytes* out = pace_bytes_from_raw(stack_buf, (size_t)n);
            return (PaceResult){1, out, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            if (direct_out) pace_release(direct_out);
            return pace_net_err_str("Socket recvBytes failed", err);
        }
        int ready = pace_net_wait_ready(sock, 0, timeout_ms);
        if (ready == 0) {
            if (direct_out) pace_release(direct_out);
            return (PaceResult){0, NULL, pace_string_new("Socket recvBytes timed out")};
        }
        if (ready < 0) {
            if (direct_out) pace_release(direct_out);
            return pace_net_err_str("Socket recvBytes poll failed", pace_net_last_err());
        }
    }
}

void pace_net_close(int64_t fd) {
    if (fd >= 0) {
        pace_reactor_forget_fd((intptr_t)fd);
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
    char stack_buf[4096];
    char* heap_buf = NULL;
    char* buf = stack_buf;
    if ((size_t)max_bytes > sizeof(stack_buf)) {
        heap_buf = (char*)mi_malloc((size_t)max_bytes);
        if (!heap_buf) {
            return (PaceResult){0, NULL, pace_string_new("Out of memory")};
        }
        buf = heap_buf;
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
            if (heap_buf) mi_free(heap_buf);
            return (PaceResult){1, out, NULL};
        }
        int err = pace_net_last_err();
        if (!pace_net_is_wouldblock(err)) {
            if (heap_buf) mi_free(heap_buf);
            return pace_net_err_str("UDP recvFrom failed", err);
        }
        int ready = pace_net_wait_ready(sock, 0, timeout_ms);
        if (ready == 0) {
            if (heap_buf) mi_free(heap_buf);
            return (PaceResult){0, NULL, pace_string_new("UDP recvFrom timed out")};
        }
        if (ready < 0) {
            if (heap_buf) mi_free(heap_buf);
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
    int gai = 0;
    pace_net_getaddrinfo_async(host->data, NULL, &hints, &res, &gai, -1);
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

int64_t pace_sock_read_raw(int64_t fd, uint8_t* buf, size_t len, int* out_wouldblock) {
    if (out_wouldblock) *out_wouldblock = 0;
    pace_sock_t sock = (pace_sock_t)fd;
#ifdef _WIN32
    int n = recv(sock, (char*)buf, pace_net_clamp_win_len(len), 0);
#else
    ssize_t n = recv(sock, buf, len, 0);
#endif
    if (n >= 0) {
        return (int64_t)n;
    }
    int err = pace_net_last_err();
    if (pace_net_is_wouldblock(err)) {
        if (out_wouldblock) *out_wouldblock = 1;
    }
    return -1;
}

int64_t pace_sock_write_raw(int64_t fd, const uint8_t* buf, size_t len, int* out_wouldblock) {
    if (out_wouldblock) *out_wouldblock = 0;
    pace_sock_t sock = (pace_sock_t)fd;
#ifdef _WIN32
    int n = send(sock, (const char*)buf, pace_net_clamp_win_len(len), 0);
#else
    ssize_t n = send(sock, buf, len, MSG_NOSIGNAL);
#endif
    if (n >= 0) {
        return (int64_t)n;
    }
    int err = pace_net_last_err();
    if (pace_net_is_wouldblock(err)) {
        if (out_wouldblock) *out_wouldblock = 1;
    }
    return -1;
}
