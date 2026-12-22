#ifdef __APPLE__
#define _DARWIN_C_SOURCE
#endif
#define _XOPEN_SOURCE 600
#include <stdio.h>
#include <stdlib.h>
#include "../pace_runtime.h"

#define FIBER_STACK_SIZE (64 * 1024)

static inline int fiber_is_done(volatile int* flag) {
#ifdef _MSC_VER
    return *flag;
#else
    return __atomic_load_n(flag, __ATOMIC_ACQUIRE);
#endif
}

static inline void fiber_set_done(volatile int* flag) {
#ifdef _MSC_VER
    *flag = 1;
#else
    __atomic_store_n(flag, 1, __ATOMIC_RELEASE);
#endif
}

static inline int fiber_is_awaited(volatile int* flag) {
#ifdef _MSC_VER
    return *flag;
#else
    return __atomic_load_n(flag, __ATOMIC_ACQUIRE);
#endif
}

static inline void fiber_set_awaited(volatile int* flag) {
#ifdef _MSC_VER
    *flag = 1;
#else
    __atomic_store_n(flag, 1, __ATOMIC_RELEASE);
#endif
}

#if !defined(_WIN32)
#include <pthread.h>
#endif

#if defined(_WIN32)
#if defined(_M_X64) || defined(__x86_64__) || defined(_M_ARM64) || defined(__aarch64__)
#define PACE_USE_ASM_CTX 1
#else
#define PACE_USE_WIN_FIBERS 1
#endif
#elif defined(__x86_64__) || defined(_M_X64) || defined(__aarch64__)
#define PACE_USE_ASM_CTX 1
#endif

#ifdef PACE_USE_ASM_CTX
#ifdef _MSC_VER
#define PACE_ALIGN16 __declspec(align(16))
#else
#define PACE_ALIGN16 __attribute__((aligned(16)))
#endif

#if defined(_WIN32) && (defined(__x86_64__) || defined(_M_X64))
typedef struct PACE_ALIGN16 PaceContext {
    uint64_t rbx;
    uint64_t rbp;
    uint64_t rdi;
    uint64_t rsi;
    uint64_t r12;
    uint64_t r13;
    uint64_t r14;
    uint64_t r15;
    uint64_t rsp;
    uint64_t rip;
    uint64_t nt_tib_stack_base;
    uint64_t nt_tib_stack_limit;
    uint64_t nt_tib_dealloc_stack;
    uint64_t _pad;
    uint64_t xmm6_15[20];
} PaceContext;
#elif defined(__x86_64__) || defined(_M_X64)
typedef struct PaceContext {
    uint64_t rbx;
    uint64_t rbp;
    uint64_t r12;
    uint64_t r13;
    uint64_t r14;
    uint64_t r15;
    uint64_t rsp;
    uint64_t rip;
} PaceContext;
#elif defined(_WIN32) && (defined(__aarch64__) || defined(_M_ARM64))
typedef struct PACE_ALIGN16 PaceContext {
    uint64_t x19, x20;
    uint64_t x21, x22;
    uint64_t x23, x24;
    uint64_t x25, x26;
    uint64_t x27, x28;
    uint64_t x29, x30;
    uint64_t sp;
    uint64_t nt_tib_stack_base;
    uint64_t nt_tib_stack_limit;
    uint64_t nt_tib_dealloc_stack;
    uint64_t d8, d9;
    uint64_t d10, d11;
    uint64_t d12, d13;
    uint64_t d14, d15;
} PaceContext;
#elif defined(__aarch64__)
typedef struct PaceContext {
    uint64_t x19, x20;
    uint64_t x21, x22;
    uint64_t x23, x24;
    uint64_t x25, x26;
    uint64_t x27, x28;
    uint64_t x29, x30;
    uint64_t sp;
    uint64_t _pad;
    uint64_t d8, d9;
    uint64_t d10, d11;
    uint64_t d12, d13;
    uint64_t d14, d15;
} PaceContext;
#endif
extern void pace_ctx_swap(PaceContext* from, PaceContext* to);
static inline void pace_ctx_make(
    PaceContext* ctx,
    void* stack_bottom,
    void* stack_top,
    void* stack_base,
    void (*entry)(void)
) {
    memset(ctx, 0, sizeof(*ctx));
    uintptr_t sp = (uintptr_t)stack_top & ~(uintptr_t)15;
#if defined(_WIN32) && (defined(__x86_64__) || defined(_M_X64))
    sp -= 40;
    *(uintptr_t*)sp = 0;
    ctx->rsp = (uint64_t)sp;
    ctx->rip = (uint64_t)(uintptr_t)entry;
    ctx->nt_tib_stack_base = (uint64_t)(uintptr_t)stack_top;
    ctx->nt_tib_stack_limit = (uint64_t)(uintptr_t)stack_bottom;
    ctx->nt_tib_dealloc_stack = (uint64_t)(uintptr_t)stack_base;
#elif defined(__x86_64__) || defined(_M_X64)
    (void)stack_bottom;
    (void)stack_base;
    sp -= sizeof(uintptr_t);
    *(uintptr_t*)sp = 0;
    ctx->rsp = (uint64_t)sp;
    ctx->rip = (uint64_t)(uintptr_t)entry;
#elif defined(_WIN32) && (defined(__aarch64__) || defined(_M_ARM64))
    ctx->sp = (uint64_t)sp;
    ctx->x30 = (uint64_t)(uintptr_t)entry;
    ctx->nt_tib_stack_base = (uint64_t)(uintptr_t)stack_top;
    ctx->nt_tib_stack_limit = (uint64_t)(uintptr_t)stack_bottom;
    ctx->nt_tib_dealloc_stack = (uint64_t)(uintptr_t)stack_base;
#elif defined(__aarch64__)
    (void)stack_bottom;
    (void)stack_base;
    ctx->sp = (uint64_t)sp;
    ctx->x30 = (uint64_t)(uintptr_t)entry;
#endif
}
#elif !defined(_WIN32)
#ifdef __APPLE__
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
#endif
#include <ucontext.h>
typedef ucontext_t PaceContext;
#endif

#ifndef _WIN32

#if defined(__SANITIZE_ADDRESS__)
#include <sanitizer/common_interface_defs.h>
#define PACE_ASAN_FIBER 1
#elif defined(__has_feature)
#if __has_feature(address_sanitizer)
#include <sanitizer/common_interface_defs.h>
#define PACE_ASAN_FIBER 1
#endif
#endif
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include <errno.h>
#ifdef __linux__
#include <sys/epoll.h>
#include <sys/eventfd.h>
#elif defined(__APPLE__)
#include <sys/event.h>
#include <poll.h>
#else
#include <poll.h>
#endif

#ifndef MAP_ANONYMOUS
#define MAP_ANONYMOUS MAP_ANON
#endif

#define PACE_THREAD_LOCAL __thread

typedef struct PaceReactorState PaceReactorState;

#ifdef __linux__
static void init_reactor_platform(PaceReactorState* r);
#elif defined(__APPLE__)
static void init_reactor_platform(PaceReactorState* r);
#endif

static inline void lock_all_fibers(void) {
}

static inline void unlock_all_fibers(void) {
}

static long long current_time_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static PaceReactorState* get_reactor(void);
static PaceReactorState* get_main_reactor(void);

static void platform_wait_cond_reactor(PaceReactorState* r, volatile int* done_flag, long long timeout_ms);
static uint64_t platform_read_sched_epoch_reactor(PaceReactorState* r);
static void platform_wait_cond_epoch_reactor(PaceReactorState* r, uint64_t expected_epoch, long long timeout_ms);
static void platform_wake_scheduler_locked_reactor(PaceReactorState* r);
static void platform_notify_done_reactor(PaceReactorState* r, volatile int* done_flag);
static void platform_sched_lock_reactor(PaceReactorState* r);
static void platform_sched_unlock_reactor(PaceReactorState* r);

static inline void platform_wait_cond(volatile int* done_flag, long long timeout_ms) {
    platform_wait_cond_reactor(get_reactor(), done_flag, timeout_ms);
}

static inline uint64_t platform_read_sched_epoch(void) {
    return platform_read_sched_epoch_reactor(get_reactor());
}

static inline void platform_wait_cond_epoch(uint64_t expected_epoch, long long timeout_ms) {
    platform_wait_cond_epoch_reactor(get_reactor(), expected_epoch, timeout_ms);
}

static inline void platform_notify_done(volatile int* done_flag) {
    platform_notify_done_reactor(get_reactor(), done_flag);
}

#else // _WIN32

#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <windows.h>

#ifdef _MSC_VER
#define PACE_THREAD_LOCAL __declspec(thread)
#else
#define PACE_THREAD_LOCAL __thread
#endif

typedef struct PaceReactorState PaceReactorState;

typedef struct WinIocpWaitCtx {
    HANDLE iocp;
    intptr_t fd;
} WinIocpWaitCtx;

static VOID CALLBACK win_iocp_wait_cb(PVOID lpParameter, BOOLEAN TimerOrWaitFired) {
    (void)TimerOrWaitFired;
    WinIocpWaitCtx* ctx = (WinIocpWaitCtx*)lpParameter;
    if (ctx && ctx->iocp) {
        PostQueuedCompletionStatus(ctx->iocp, 0, (ULONG_PTR)ctx->fd, NULL);
    }
}

static inline void lock_all_fibers(void) {
}

static inline void unlock_all_fibers(void) {
}

static long long current_time_ms(void) {
    return (long long)GetTickCount64();
}

static PaceReactorState* get_reactor(void);
static PaceReactorState* get_main_reactor(void);

static void platform_wait_cond_reactor(PaceReactorState* r, volatile int* done_flag, long long timeout_ms);
static uint64_t platform_read_sched_epoch_reactor(PaceReactorState* r);
static void platform_wait_cond_epoch_reactor(PaceReactorState* r, uint64_t expected_epoch, long long timeout_ms);
static void platform_wake_scheduler_locked_reactor(PaceReactorState* r);
static void platform_notify_done_reactor(PaceReactorState* r, volatile int* done_flag);
static void platform_sched_lock_reactor(PaceReactorState* r);
static void platform_sched_unlock_reactor(PaceReactorState* r);

static inline void platform_wait_cond(volatile int* done_flag, long long timeout_ms) {
    platform_wait_cond_reactor(get_reactor(), done_flag, timeout_ms);
}

static inline uint64_t platform_read_sched_epoch(void) {
    return platform_read_sched_epoch_reactor(get_reactor());
}

static inline void platform_wait_cond_epoch(uint64_t expected_epoch, long long timeout_ms) {
    platform_wait_cond_epoch_reactor(get_reactor(), expected_epoch, timeout_ms);
}

static inline void platform_notify_done(volatile int* done_flag) {
    platform_notify_done_reactor(get_reactor(), done_flag);
}

#endif // _WIN32

typedef struct PaceFiber {
#ifndef PACE_USE_WIN_FIBERS
    PaceContext* ctx;
    void* stack;
    void* stack_base;
    size_t stack_alloc_size;
#ifdef PACE_ASAN_FIBER
    void* asan_fake_stack;
#endif
#else
    LPVOID win_fiber;
#endif
    int is_sleep;
    void (*func)(void*);
    void* arg;
    long long sleep_ms;
    volatile int is_done;
    void* result;
    int result_is_arc;
    struct PaceFiber* waiting_on;
    struct PaceFiber* next;
    struct PaceReactorState* owner;
    volatile int awaited;
} PaceFiber;

typedef struct SleepEntry {
    PaceFiber* fiber;
    long long wakeup_time_ms;
    struct SleepEntry* next;
} SleepEntry;

typedef struct IoWaitEntry {
    PaceFiber* fiber;
    intptr_t fd;
    int for_write;
    long long deadline_ms;
    int result;
#ifdef _WIN32
    WSAEVENT wsa_event;
    HANDLE wait_handle;
#endif
    struct IoWaitEntry* next;
    struct IoWaitEntry* deadline_next;
} IoWaitEntry;

#define FD_WAIT_BUCKETS 1024
typedef struct FdWaitSlot {
    intptr_t fd;
    IoWaitEntry* readers;
    IoWaitEntry* writers;
    int epoll_registered;
    struct FdWaitSlot* hash_next;
} FdWaitSlot;

#ifndef PACE_USE_WIN_FIBERS
#define FIBER_POOL_MAX 64
typedef struct PooledFiberCtx {
    PaceContext* ctx;
    void* stack;
    void* stack_base;
    size_t stack_alloc_size;
} PooledFiberCtx;
#endif

struct PaceNotifyWaitState;

struct PaceReactorState {
    PaceFiber* ready_queue_head;
    PaceFiber* ready_queue_tail;
    PaceFiber* pending_fiber_head;
    PaceFiber* pending_fiber_tail;
    PaceFiber* wake_fiber_head;
    PaceFiber* wake_fiber_tail;
    SleepEntry* sleep_queue;
    FdWaitSlot* fd_wait_buckets[FD_WAIT_BUCKETS];
    size_t io_wait_count;
    IoWaitEntry* io_deadline_head;
    size_t notify_wait_count;
    struct PaceNotifyWaitState* notify_deadline_head;
    uint64_t notify_epoch;
    volatile int refcount;
    int is_main;
#ifndef PACE_USE_WIN_FIBERS
    PaceContext main_loop_ctx;
#ifdef PACE_ASAN_FIBER
    void* main_asan_fake_stack;
#endif
    PooledFiberCtx fiber_ctx_pool[FIBER_POOL_MAX];
    size_t fiber_ctx_pool_len;
#else
    LPVOID main_loop_fiber;
#endif
#ifndef _WIN32
    pthread_mutex_t wake_mutex;
    pthread_cond_t wake_cond;
#ifdef __linux__
    int epoll_fd;
    int wake_fd;
    int reactor_inited;
#elif defined(__APPLE__)
    int kq_fd;
    int reactor_inited;
#endif
#else
    CRITICAL_SECTION wake_cs;
    CONDITION_VARIABLE wake_cond;
    HANDLE iocp;
    int reactor_inited;
#endif
};

static PACE_THREAD_LOCAL PaceFiber* current_fiber = NULL;
static PACE_THREAD_LOCAL int in_actor_worker = 0;
static PACE_THREAD_LOCAL PaceReactorState* tls_reactor = NULL;
static PACE_THREAD_LOCAL int64_t tls_worker_id = 0;
static PaceReactorState* main_reactor_ptr = NULL;

static void* pace_xmalloc(size_t size) {
    void* ptr = mi_malloc(size);
    if (!ptr) {
        fprintf(stderr, "Fatal error: out of memory in concurrency runtime\n");
        abort();
    }
    return ptr;
}

static void reactor_init_sync(PaceReactorState* r) {
#ifndef _WIN32
    pthread_mutex_init(&r->wake_mutex, NULL);
#ifdef __APPLE__
    pthread_cond_init(&r->wake_cond, NULL);
#else
    pthread_condattr_t attr;
    pthread_condattr_init(&attr);
    pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    pthread_cond_init(&r->wake_cond, &attr);
    pthread_condattr_destroy(&attr);
#endif
#else
    InitializeCriticalSection(&r->wake_cs);
    InitializeConditionVariable(&r->wake_cond);
#endif
}

static void reactor_destroy_sync(PaceReactorState* r) {
#ifndef _WIN32
    pthread_cond_destroy(&r->wake_cond);
    pthread_mutex_destroy(&r->wake_mutex);
#else
    DeleteCriticalSection(&r->wake_cs);
#endif
}

static void init_reactor_platform(PaceReactorState* r) {
    if (r->reactor_inited) return;
    r->reactor_inited = 1;
#ifdef __linux__
    r->epoll_fd = epoll_create1(EPOLL_CLOEXEC);
    r->wake_fd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    if (r->epoll_fd >= 0 && r->wake_fd >= 0) {
        struct epoll_event ev;
        ev.events = EPOLLIN;
        ev.data.fd = -1;
        epoll_ctl(r->epoll_fd, EPOLL_CTL_ADD, r->wake_fd, &ev);
    }
#elif defined(__APPLE__)
    r->kq_fd = kqueue();
    if (r->kq_fd >= 0) {
        struct kevent kev;
        EV_SET(&kev, 1, EVFILT_USER, EV_ADD | EV_CLEAR, 0, 0, NULL);
        kevent(r->kq_fd, &kev, 1, NULL, 0, NULL);
    }
#elif defined(_WIN32)
    r->iocp = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
#endif
}

static void close_reactor_platform(PaceReactorState* r) {
#ifdef __linux__
    if (r->wake_fd >= 0) {
        close(r->wake_fd);
        r->wake_fd = -1;
    }
    if (r->epoll_fd >= 0) {
        close(r->epoll_fd);
        r->epoll_fd = -1;
    }
#elif defined(__APPLE__)
    if (r->kq_fd >= 0) {
        close(r->kq_fd);
        r->kq_fd = -1;
    }
#elif defined(_WIN32)
    if (r->iocp) {
        CloseHandle(r->iocp);
        r->iocp = NULL;
    }
#endif
    r->reactor_inited = 0;
}

static PaceReactorState* create_reactor_state(void) {
    PaceReactorState* r = (PaceReactorState*)mi_calloc(1, sizeof(PaceReactorState));
    if (!r) {
        fprintf(stderr, "Fatal error: out of memory allocating reactor state\n");
        abort();
    }
    r->refcount = 1;
#ifdef __linux__
    r->epoll_fd = -1;
    r->wake_fd = -1;
#elif defined(__APPLE__)
    r->kq_fd = -1;
#endif
    reactor_init_sync(r);
    return r;
}

static void drain_fiber_ctx_pool(PaceReactorState* r);
static void free_fd_wait_slots(PaceReactorState* r);

static void reactor_retain(PaceReactorState* r) {
    if (!r) return;
#ifdef _MSC_VER
    InterlockedIncrement((LONG*)&r->refcount);
#else
    __atomic_fetch_add(&r->refcount, 1, __ATOMIC_RELAXED);
#endif
}

static void reactor_release(PaceReactorState* r) {
    if (!r || r->is_main) return;
#ifdef _MSC_VER
    if (InterlockedDecrement((LONG*)&r->refcount) == 0) {
#else
    if (__atomic_sub_fetch(&r->refcount, 1, __ATOMIC_ACQ_REL) == 0) {
#endif
        drain_fiber_ctx_pool(r);
        free_fd_wait_slots(r);
        close_reactor_platform(r);
        reactor_destroy_sync(r);
        mi_free(r);
    }
}

static PaceReactorState* get_reactor(void) {
    if (!tls_reactor) {
        PaceReactorState* r = create_reactor_state();
#ifdef _MSC_VER
        PaceReactorState* expected = NULL;
        if (InterlockedCompareExchangePointer((PVOID*)&main_reactor_ptr, r, expected) == NULL) {
            r->is_main = 1;
        }
#else
        PaceReactorState* expected = NULL;
        if (__atomic_compare_exchange_n(&main_reactor_ptr, &expected, r, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE)) {
            r->is_main = 1;
        }
#endif
        tls_reactor = r;
    }
    return tls_reactor;
}

static PaceReactorState* get_main_reactor(void) {
#ifdef _MSC_VER
    PaceReactorState* m = (PaceReactorState*)main_reactor_ptr;
#else
    PaceReactorState* m = __atomic_load_n(&main_reactor_ptr, __ATOMIC_ACQUIRE);
#endif
    if (m) return m;
    return get_reactor();
}

static void platform_sched_lock_reactor(PaceReactorState* r) {
#ifndef _WIN32
    pthread_mutex_lock(&r->wake_mutex);
#else
    EnterCriticalSection(&r->wake_cs);
#endif
}

static void platform_sched_unlock_reactor(PaceReactorState* r) {
#ifndef _WIN32
    pthread_mutex_unlock(&r->wake_mutex);
#else
    LeaveCriticalSection(&r->wake_cs);
#endif
}

static void platform_wake_scheduler_locked_reactor(PaceReactorState* r) {
    r->notify_epoch++;
#ifndef _WIN32
    pthread_cond_broadcast(&r->wake_cond);
#ifdef __linux__
    if (r->wake_fd >= 0) {
        uint64_t one = 1;
        ssize_t unused = write(r->wake_fd, &one, sizeof(one));
        (void)unused;
    }
#elif defined(__APPLE__)
    if (r->kq_fd >= 0) {
        struct kevent kev;
        EV_SET(&kev, 1, EVFILT_USER, 0, NOTE_TRIGGER, 0, NULL);
        kevent(r->kq_fd, &kev, 1, NULL, 0, NULL);
    }
#endif
#else
    WakeAllConditionVariable(&r->wake_cond);
    if (r->iocp) {
        PostQueuedCompletionStatus(r->iocp, 0, 0, NULL);
    }
#endif
}

static void platform_notify_done_reactor(PaceReactorState* r, volatile int* done_flag) {
    if (!r) r = get_main_reactor();
    platform_sched_lock_reactor(r);
    fiber_set_done(done_flag);
    platform_wake_scheduler_locked_reactor(r);
    platform_sched_unlock_reactor(r);
}

static uint64_t platform_read_sched_epoch_reactor(PaceReactorState* r) {
    platform_sched_lock_reactor(r);
    uint64_t ep = r->notify_epoch;
    platform_sched_unlock_reactor(r);
    return ep;
}

static void platform_wait_cond_reactor(PaceReactorState* r, volatile int* done_flag, long long timeout_ms) {
    platform_sched_lock_reactor(r);
    if (!done_flag || !fiber_is_done(done_flag)) {
        if (timeout_ms < 0) {
            if (done_flag) {
                while (!fiber_is_done(done_flag)) {
#ifndef _WIN32
                    pthread_cond_wait(&r->wake_cond, &r->wake_mutex);
#else
                    SleepConditionVariableCS(&r->wake_cond, &r->wake_cs, INFINITE);
#endif
                }
            } else {
#ifndef _WIN32
                pthread_cond_wait(&r->wake_cond, &r->wake_mutex);
#else
                SleepConditionVariableCS(&r->wake_cond, &r->wake_cs, INFINITE);
#endif
            }
        } else if (timeout_ms > 0) {
#ifdef __APPLE__
            struct timespec rel;
            rel.tv_sec = timeout_ms / 1000;
            rel.tv_nsec = (timeout_ms % 1000) * 1000000L;
            pthread_cond_timedwait_relative_np(&r->wake_cond, &r->wake_mutex, &rel);
#elif !defined(_WIN32)
            struct timespec ts;
            clock_gettime(CLOCK_MONOTONIC, &ts);
            ts.tv_sec += timeout_ms / 1000;
            ts.tv_nsec += (timeout_ms % 1000) * 1000000L;
            if (ts.tv_nsec >= 1000000000L) {
                ts.tv_sec += 1;
                ts.tv_nsec -= 1000000000L;
            }
            pthread_cond_timedwait(&r->wake_cond, &r->wake_mutex, &ts);
#else
            SleepConditionVariableCS(&r->wake_cond, &r->wake_cs, (DWORD)timeout_ms);
#endif
        }
    }
    platform_sched_unlock_reactor(r);
}

static void platform_wait_cond_epoch_reactor(PaceReactorState* r, uint64_t expected_epoch, long long timeout_ms) {
    platform_sched_lock_reactor(r);
    if (r->notify_epoch == expected_epoch) {
        if (timeout_ms < 0) {
            while (r->notify_epoch == expected_epoch) {
#ifndef _WIN32
                pthread_cond_wait(&r->wake_cond, &r->wake_mutex);
#else
                SleepConditionVariableCS(&r->wake_cond, &r->wake_cs, INFINITE);
#endif
            }
        } else if (timeout_ms > 0) {
#ifdef __APPLE__
            struct timespec rel;
            rel.tv_sec = timeout_ms / 1000;
            rel.tv_nsec = (timeout_ms % 1000) * 1000000L;
            pthread_cond_timedwait_relative_np(&r->wake_cond, &r->wake_mutex, &rel);
#elif !defined(_WIN32)
            struct timespec ts;
            clock_gettime(CLOCK_MONOTONIC, &ts);
            ts.tv_sec += timeout_ms / 1000;
            ts.tv_nsec += (timeout_ms % 1000) * 1000000L;
            if (ts.tv_nsec >= 1000000000L) {
                ts.tv_sec += 1;
                ts.tv_nsec -= 1000000000L;
            }
            pthread_cond_timedwait(&r->wake_cond, &r->wake_mutex, &ts);
#else
            SleepConditionVariableCS(&r->wake_cond, &r->wake_cs, (DWORD)timeout_ms);
#endif
        }
    }
    platform_sched_unlock_reactor(r);
}

#ifdef PACE_USE_WIN_FIBERS
static void ensure_main_fiber(PaceReactorState* r) {
    if (!r->main_loop_fiber) {
        r->main_loop_fiber = ConvertThreadToFiber(NULL);
        if (!r->main_loop_fiber) {
            r->main_loop_fiber = GetCurrentFiber();
        }
    }
}
#endif

static void platform_free_fiber_ctx(PaceFiber* fiber);

static void pace_fiber_deinit(void* ptr) {
    PaceFiber* fiber = (PaceFiber*)ptr;
    if (!fiber) return;
    platform_free_fiber_ctx(fiber);
    if (fiber->result_is_arc && fiber->result) {
        pace_release_fast(fiber->result);
        fiber->result = NULL;
    }
}

static PaceFiber* alloc_fiber_base(void) {
    PaceFiber* fiber = (PaceFiber*)pace_alloc(sizeof(PaceFiber), pace_fiber_deinit);
    return fiber;
}

static void register_fiber(PaceFiber* fiber) {
    fiber->awaited = 0;
}

#ifndef PACE_USE_WIN_FIBERS
static void alloc_guarded_fiber_stack(void** out_stack, void** out_base, size_t* out_alloc_size) {
#ifdef _WIN32
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    size_t page_size = (si.dwPageSize > 0) ? (size_t)si.dwPageSize : 4096;
    size_t total_size = page_size + FIBER_STACK_SIZE;
    void* base = VirtualAlloc(NULL, total_size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!base) {
        fprintf(stderr, "Fatal error: VirtualAlloc failed for fiber stack\n");
        abort();
    }
    DWORD old_prot = 0;
    if (!VirtualProtect(base, page_size, PAGE_NOACCESS, &old_prot)) {
        VirtualFree(base, 0, MEM_RELEASE);
        fprintf(stderr, "Fatal error: VirtualProtect guard page failed\n");
        abort();
    }
    *out_base = base;
    *out_alloc_size = total_size;
    *out_stack = (char*)base + page_size;
#else
    long pg = sysconf(_SC_PAGESIZE);
    size_t page_size = (pg > 0) ? (size_t)pg : 4096;
    size_t total_size = page_size + FIBER_STACK_SIZE;
    void* base = mmap(NULL, total_size, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (base == MAP_FAILED) {
        fprintf(stderr, "Fatal error: mmap failed for fiber stack\n");
        abort();
    }
    if (mprotect(base, page_size, PROT_NONE) != 0) {
        munmap(base, total_size);
        fprintf(stderr, "Fatal error: mprotect guard page failed\n");
        abort();
    }
    *out_base = base;
    *out_alloc_size = total_size;
    *out_stack = (char*)base + page_size;
#endif
}

static void free_guarded_fiber_stack(void* base, size_t alloc_size) {
#ifdef _WIN32
    (void)alloc_size;
    if (base) {
        VirtualFree(base, 0, MEM_RELEASE);
    }
#else
    if (base && alloc_size > 0) {
        munmap(base, alloc_size);
    }
#endif
}

static void acquire_fiber_ctx(PaceReactorState* r, PaceFiber* fiber) {
    if (r->fiber_ctx_pool_len > 0) {
        PooledFiberCtx pooled = r->fiber_ctx_pool[--r->fiber_ctx_pool_len];
        fiber->ctx = pooled.ctx;
        fiber->stack = pooled.stack;
        fiber->stack_base = pooled.stack_base;
        fiber->stack_alloc_size = pooled.stack_alloc_size;
    } else {
        fiber->ctx = (PaceContext*)pace_xmalloc(sizeof(PaceContext));
        alloc_guarded_fiber_stack(&fiber->stack, &fiber->stack_base, &fiber->stack_alloc_size);
    }
}

static void reclaim_fiber_ctx(PaceReactorState* r, PaceFiber* fiber) {
    if (!fiber->ctx && !fiber->stack && !fiber->stack_base) return;
    if (fiber->ctx && fiber->stack && fiber->stack_base && r->fiber_ctx_pool_len < FIBER_POOL_MAX) {
        r->fiber_ctx_pool[r->fiber_ctx_pool_len++] = (PooledFiberCtx){
            .ctx = fiber->ctx,
            .stack = fiber->stack,
            .stack_base = fiber->stack_base,
            .stack_alloc_size = fiber->stack_alloc_size,
        };
        fiber->ctx = NULL;
        fiber->stack = NULL;
        fiber->stack_base = NULL;
        fiber->stack_alloc_size = 0;
        return;
    }
    free_guarded_fiber_stack(fiber->stack_base, fiber->stack_alloc_size);
    fiber->stack_base = NULL;
    fiber->stack_alloc_size = 0;
    fiber->stack = NULL;
    if (fiber->ctx) {
        mi_free(fiber->ctx);
        fiber->ctx = NULL;
    }
}

static void drain_fiber_ctx_pool(PaceReactorState* r) {
    while (r->fiber_ctx_pool_len > 0) {
        PooledFiberCtx pooled = r->fiber_ctx_pool[--r->fiber_ctx_pool_len];
        free_guarded_fiber_stack(pooled.stack_base, pooled.stack_alloc_size);
        mi_free(pooled.ctx);
    }
}
#else
static void reclaim_fiber_ctx(PaceReactorState* r, PaceFiber* fiber) {
    (void)r;
    if (fiber->win_fiber) {
        DeleteFiber(fiber->win_fiber);
        fiber->win_fiber = NULL;
    }
}

static void drain_fiber_ctx_pool(PaceReactorState* r) { (void)r; }
#endif

static void platform_free_fiber_ctx(PaceFiber* fiber) {
#ifndef PACE_USE_WIN_FIBERS
    if (fiber->stack_base) {
        free_guarded_fiber_stack(fiber->stack_base, fiber->stack_alloc_size);
        fiber->stack_base = NULL;
        fiber->stack_alloc_size = 0;
        fiber->stack = NULL;
    } else if (fiber->stack) {
        fiber->stack = NULL;
    }
    if (fiber->ctx) {
        mi_free(fiber->ctx);
        fiber->ctx = NULL;
    }
#else
    if (fiber->win_fiber) {
        DeleteFiber(fiber->win_fiber);
        fiber->win_fiber = NULL;
    }
#endif
}

static void free_fd_wait_slots(PaceReactorState* r) {
    for (size_t i = 0; i < FD_WAIT_BUCKETS; i++) {
        FdWaitSlot* slot = r->fd_wait_buckets[i];
        r->fd_wait_buckets[i] = NULL;
        while (slot) {
            FdWaitSlot* next = slot->hash_next;
            mi_free(slot);
            slot = next;
        }
    }
    r->io_wait_count = 0;
    r->io_deadline_head = NULL;
}

static void cleanup_all_fibers(void) {
    PaceReactorState* r = get_reactor();
    drain_fiber_ctx_pool(r);
    free_fd_wait_slots(r);
}

static void enqueue_fiber(PaceReactorState* r, PaceFiber* fiber) {
    fiber->next = NULL;
    if (r->ready_queue_tail) {
        r->ready_queue_tail->next = fiber;
        r->ready_queue_tail = fiber;
    } else {
        r->ready_queue_head = r->ready_queue_tail = fiber;
    }
}

static PaceFiber* dequeue_fiber(PaceReactorState* r) {
    if (!r->ready_queue_head) return NULL;
    PaceFiber* f = r->ready_queue_head;
    r->ready_queue_head = f->next;
    if (!r->ready_queue_head) r->ready_queue_tail = NULL;
    return f;
}

static void enqueue_pending_fiber(PaceReactorState* r, PaceFiber* fiber) {
    fiber->next = NULL;
    platform_sched_lock_reactor(r);
    if (r->pending_fiber_tail) {
        r->pending_fiber_tail->next = fiber;
        r->pending_fiber_tail = fiber;
    } else {
        r->pending_fiber_tail = fiber;
#ifdef _MSC_VER
        r->pending_fiber_head = fiber;
#else
        __atomic_store_n(&r->pending_fiber_head, fiber, __ATOMIC_RELEASE);
#endif
    }
    platform_wake_scheduler_locked_reactor(r);
    platform_sched_unlock_reactor(r);
}

static int has_pending_fibers(PaceReactorState* r) {
#ifdef _MSC_VER
    platform_sched_lock_reactor(r);
    int has = r->pending_fiber_head != NULL || r->wake_fiber_head != NULL;
    platform_sched_unlock_reactor(r);
    return has;
#else
    return __atomic_load_n(&r->pending_fiber_head, __ATOMIC_ACQUIRE) != NULL
        || __atomic_load_n(&r->wake_fiber_head, __ATOMIC_ACQUIRE) != NULL;
#endif
}

static void enqueue_wake_fiber(PaceReactorState* r, PaceFiber* fiber) {
    fiber->next = NULL;
    platform_sched_lock_reactor(r);
    if (r->wake_fiber_tail) {
        r->wake_fiber_tail->next = fiber;
        r->wake_fiber_tail = fiber;
    } else {
        r->wake_fiber_tail = fiber;
#ifdef _MSC_VER
        r->wake_fiber_head = fiber;
#else
        __atomic_store_n(&r->wake_fiber_head, fiber, __ATOMIC_RELEASE);
#endif
    }
    platform_wake_scheduler_locked_reactor(r);
    platform_sched_unlock_reactor(r);
}

static inline int is_external_wait(void* w) {
    return w == (void*)1 || w == (void*)2 || w == (void*)3;
}

typedef struct PaceNotifyWaitState {
    PaceFiber* fiber;
    PaceReactorState* owner;
    volatile int woken;
    int timed_out;
    int is_fiber;
    int in_deadline_list;
    long long deadline_ms;
    struct PaceNotifyWaitState* deadline_next;
#ifdef _WIN32
    CRITICAL_SECTION wait_cs;
    CONDITION_VARIABLE wait_cv;
#else
    pthread_mutex_t wait_mu;
    pthread_cond_t wait_cv;
#endif
} PaceNotifyWaitState;

static inline int notify_try_claim_wake(volatile int* flag) {
#ifdef _MSC_VER
    return InterlockedCompareExchange((LONG*)flag, 1, 0) == 0;
#else
    int expected = 0;
    return __atomic_compare_exchange_n(flag, &expected, 1, 0, __ATOMIC_ACQ_REL, __ATOMIC_ACQUIRE);
#endif
}

static inline int notify_is_woken(volatile int* flag) {
#ifdef _MSC_VER
    return *flag != 0;
#else
    return __atomic_load_n(flag, __ATOMIC_ACQUIRE) != 0;
#endif
}

static void remove_notify_deadline_entry(PaceReactorState* r, PaceNotifyWaitState* target) {
    if (!target->in_deadline_list) return;
    PaceNotifyWaitState** pp = &r->notify_deadline_head;
    while (*pp) {
        if (*pp == target) {
            *pp = target->deadline_next;
            target->deadline_next = NULL;
            target->in_deadline_list = 0;
            return;
        }
        pp = &(*pp)->deadline_next;
    }
    target->in_deadline_list = 0;
}

static long long next_notify_deadline_wait(PaceReactorState* r, long long max_wait_ms) {
    if (!r->notify_deadline_head) return max_wait_ms;
    long long now = current_time_ms();
    long long best = max_wait_ms;
    PaceNotifyWaitState* cur = r->notify_deadline_head;
    while (cur) {
        long long rem = cur->deadline_ms - now;
        if (rem < 0) rem = 0;
        if (best < 0 || rem < best) best = rem;
        cur = cur->deadline_next;
    }
    return best;
}

static void expire_notify_deadlines(PaceReactorState* r) {
    if (!r->notify_deadline_head) return;
    long long now = current_time_ms();
    PaceNotifyWaitState** pp = &r->notify_deadline_head;
    while (*pp) {
        PaceNotifyWaitState* st = *pp;
        if (now >= st->deadline_ms) {
            *pp = st->deadline_next;
            st->deadline_next = NULL;
            st->in_deadline_list = 0;
            if (notify_try_claim_wake(&st->woken)) {
                st->timed_out = 1;
                enqueue_fiber(r, st->fiber);
            }
        } else {
            pp = &st->deadline_next;
        }
    }
}

static void drain_pending_fibers(PaceReactorState* r);

static void insert_sleep_entry(PaceReactorState* r, PaceFiber* fiber, long long ms) {
    SleepEntry* entry = (SleepEntry*)pace_xmalloc(sizeof(SleepEntry));
    entry->fiber = fiber;
    entry->wakeup_time_ms = current_time_ms() + ms;

    if (!r->sleep_queue || r->sleep_queue->wakeup_time_ms >= entry->wakeup_time_ms) {
        entry->next = r->sleep_queue;
        r->sleep_queue = entry;
    } else {
        SleepEntry* curr = r->sleep_queue;
        while (curr->next && curr->next->wakeup_time_ms < entry->wakeup_time_ms) {
            curr = curr->next;
        }
        entry->next = curr->next;
        curr->next = entry;
    }
}

static void pace_check_sleep_queue(PaceReactorState* r) {
    long long now = current_time_ms();
    SleepEntry* prev = NULL;
    SleepEntry* curr = r->sleep_queue;
    while (curr) {
        if (now >= curr->wakeup_time_ms) {
            enqueue_fiber(r, curr->fiber);
            SleepEntry* to_free = curr;
            if (prev) {
                prev->next = curr->next;
                curr = curr->next;
            } else {
                r->sleep_queue = curr->next;
                curr = curr->next;
            }
            mi_free(to_free);
        } else {
            prev = curr;
            curr = curr->next;
        }
    }
}

static inline size_t fd_wait_bucket(intptr_t fd) {
    return ((uintptr_t)fd * 2654435761u) & (FD_WAIT_BUCKETS - 1);
}

static FdWaitSlot* find_fd_slot(PaceReactorState* r, intptr_t fd) {
    FdWaitSlot* slot = r->fd_wait_buckets[fd_wait_bucket(fd)];
    while (slot) {
        if (slot->fd == fd) return slot;
        slot = slot->hash_next;
    }
    return NULL;
}

static FdWaitSlot* get_or_create_fd_slot(PaceReactorState* r, intptr_t fd) {
    size_t b = fd_wait_bucket(fd);
    FdWaitSlot* slot = r->fd_wait_buckets[b];
    while (slot) {
        if (slot->fd == fd) return slot;
        slot = slot->hash_next;
    }
    slot = (FdWaitSlot*)pace_xmalloc(sizeof(FdWaitSlot));
    slot->fd = fd;
    slot->readers = NULL;
    slot->writers = NULL;
    slot->epoll_registered = 0;
    slot->hash_next = r->fd_wait_buckets[b];
    r->fd_wait_buckets[b] = slot;
    return slot;
}

static void remove_deadline_entry(PaceReactorState* r, IoWaitEntry* target) {
    if (target->deadline_ms < 0) return;
    IoWaitEntry** pp = &r->io_deadline_head;
    while (*pp) {
        if (*pp == target) {
            *pp = target->deadline_next;
            target->deadline_next = NULL;
            return;
        }
        pp = &(*pp)->deadline_next;
    }
}

static void remove_slot_entry(PaceReactorState* r, FdWaitSlot* slot, IoWaitEntry* target) {
    IoWaitEntry** pp = target->for_write ? &slot->writers : &slot->readers;
    while (*pp) {
        if (*pp == target) {
            *pp = target->next;
            target->next = NULL;
            r->io_wait_count--;
            return;
        }
        pp = &(*pp)->next;
    }
}

static void wake_slot_waiters(PaceReactorState* r, FdWaitSlot* slot, int for_write, int result) {
    IoWaitEntry** head = for_write ? &slot->writers : &slot->readers;
    IoWaitEntry* list = *head;
    *head = NULL;
    while (list) {
        IoWaitEntry* e = list;
        list = e->next;
        e->next = NULL;
        remove_deadline_entry(r, e);
        r->io_wait_count--;
        e->result = result;
        enqueue_fiber(r, e->fiber);
    }
}

static long long next_io_deadline_wait(PaceReactorState* r, long long max_wait_ms) {
    if (!r->io_deadline_head) return max_wait_ms;
    long long now = current_time_ms();
    long long best = max_wait_ms;
    IoWaitEntry* cur = r->io_deadline_head;
    while (cur) {
        long long rem = cur->deadline_ms - now;
        if (rem < 0) rem = 0;
        if (best < 0 || rem < best) best = rem;
        cur = cur->deadline_next;
    }
    return best;
}

static void expire_io_deadlines(PaceReactorState* r) {
    if (!r->io_deadline_head) return;
    long long now = current_time_ms();
    IoWaitEntry** pp = &r->io_deadline_head;
    while (*pp) {
        IoWaitEntry* e = *pp;
        if (now >= e->deadline_ms) {
            *pp = e->deadline_next;
            e->deadline_next = NULL;
            FdWaitSlot* slot = find_fd_slot(r, e->fd);
            if (slot) {
                remove_slot_entry(r, slot, e);
            }
            e->result = 0;
            enqueue_fiber(r, e->fiber);
        } else {
            pp = &e->deadline_next;
        }
    }
}

#ifdef __linux__
static void ensure_epoll_registered(PaceReactorState* r, FdWaitSlot* slot) {
    if (slot->epoll_registered || r->epoll_fd < 0) return;
    struct epoll_event ev;
    ev.events = EPOLLIN | EPOLLOUT | EPOLLRDHUP | EPOLLET;
    ev.data.fd = (int)slot->fd;
    if (epoll_ctl(r->epoll_fd, EPOLL_CTL_ADD, (int)slot->fd, &ev) == 0) {
        slot->epoll_registered = 1;
    } else if (errno == EEXIST) {
        epoll_ctl(r->epoll_fd, EPOLL_CTL_MOD, (int)slot->fd, &ev);
        slot->epoll_registered = 1;
    }
}
#elif defined(__APPLE__)
static void arm_kqueue_fd(PaceReactorState* r, int fd) {
    if (r->kq_fd < 0) return;
    FdWaitSlot* slot = find_fd_slot(r, (intptr_t)fd);
    if (!slot) return;
    struct kevent ch[2];
    int n = 0;
    if (slot->readers) {
        EV_SET(&ch[n], (uintptr_t)fd, EVFILT_READ, EV_ADD | EV_ONESHOT, 0, 0, NULL);
        n++;
    }
    if (slot->writers) {
        EV_SET(&ch[n], (uintptr_t)fd, EVFILT_WRITE, EV_ADD | EV_ONESHOT, 0, 0, NULL);
        n++;
    }
    if (n > 0) {
        kevent(r->kq_fd, ch, n, NULL, 0, NULL);
    }
}
#endif

static void poll_io_reactor(PaceReactorState* r, long long max_wait_ms) {
    long long wait_ms = next_io_deadline_wait(r, max_wait_ms);
#ifdef __linux__
    init_reactor_platform(r);
    if (r->epoll_fd >= 0) {
        struct epoll_event events[64];
        int n = epoll_wait(r->epoll_fd, events, 64, (int)wait_ms);
        for (int i = 0; i < n; i++) {
            if (events[i].data.fd == -1) {
                uint64_t val;
                while (read(r->wake_fd, &val, sizeof(val)) > 0) {}
                continue;
            }
            int rfd = events[i].data.fd;
            uint32_t rev = events[i].events;
            int has_err = (rev & EPOLLERR) != 0;
            int is_hup = (rev & (EPOLLHUP | EPOLLRDHUP)) != 0;
            FdWaitSlot* slot = find_fd_slot(r, (intptr_t)rfd);
            if (!slot) continue;
            int res = has_err ? -1 : 1;
            if ((has_err || is_hup || (rev & EPOLLIN)) && slot->readers) {
                wake_slot_waiters(r, slot, 0, res);
            }
            if ((has_err || is_hup || (rev & EPOLLOUT)) && slot->writers) {
                wake_slot_waiters(r, slot, 1, res);
            }
        }
        expire_io_deadlines(r);
        return;
    }
#elif defined(__APPLE__)
    init_reactor_platform(r);
    if (r->kq_fd >= 0) {
        struct timespec ts;
        struct timespec* tsp = NULL;
        if (wait_ms >= 0) {
            ts.tv_sec = wait_ms / 1000;
            ts.tv_nsec = (wait_ms % 1000) * 1000000L;
            tsp = &ts;
        }
        struct kevent events[64];
        int n = kevent(r->kq_fd, NULL, 0, events, 64, tsp);
        for (int i = 0; i < n; i++) {
            if (events[i].filter == EVFILT_USER) {
                continue;
            }
            int rfd = (int)events[i].ident;
            int has_err = (events[i].flags & EV_ERROR) != 0;
            int is_eof = (events[i].flags & EV_EOF) != 0;
            FdWaitSlot* slot = find_fd_slot(r, (intptr_t)rfd);
            if (!slot) continue;
            int res = has_err ? -1 : 1;
            if ((has_err || is_eof || events[i].filter == EVFILT_READ) && slot->readers) {
                wake_slot_waiters(r, slot, 0, res);
            }
            if ((has_err || is_eof || events[i].filter == EVFILT_WRITE) && slot->writers) {
                wake_slot_waiters(r, slot, 1, res);
            }
            arm_kqueue_fd(r, rfd);
        }
        expire_io_deadlines(r);
        return;
    }
#elif !defined(_WIN32)
    if (r->io_wait_count > 0) {
        size_t count = r->io_wait_count;
        struct pollfd stack_pfds[64];
        struct pollfd* pfds = count <= 64
            ? stack_pfds
            : (struct pollfd*)malloc(count * sizeof(struct pollfd));
        if (pfds) {
            size_t idx = 0;
            for (size_t b = 0; b < FD_WAIT_BUCKETS && idx < count; b++) {
                for (FdWaitSlot* slot = r->fd_wait_buckets[b]; slot && idx < count; slot = slot->hash_next) {
                    if (!slot->readers && !slot->writers) continue;
                    pfds[idx].fd = (int)slot->fd;
                    pfds[idx].events = (slot->readers ? POLLIN : 0) | (slot->writers ? POLLOUT : 0);
                    pfds[idx].revents = 0;
                    idx++;
                }
            }
            int poll_wait = (wait_ms < 0) ? -1 : (int)wait_ms;
            int n = poll(pfds, (nfds_t)idx, poll_wait);
            if (n > 0) {
                for (size_t i = 0; i < idx; i++) {
                    short rev = pfds[i].revents;
                    if (!rev) continue;
                    FdWaitSlot* slot = find_fd_slot(r, (intptr_t)pfds[i].fd);
                    if (!slot) continue;
                    int has_err = (rev & (POLLERR | POLLNVAL)) != 0;
                    int is_hup = (rev & POLLHUP) != 0;
                    int res = has_err ? -1 : 1;
                    if ((has_err || is_hup || (rev & POLLIN)) && slot->readers) {
                        wake_slot_waiters(r, slot, 0, res);
                    }
                    if ((has_err || is_hup || (rev & POLLOUT)) && slot->writers) {
                        wake_slot_waiters(r, slot, 1, res);
                    }
                }
            }
            if (pfds != stack_pfds) {
                free(pfds);
            }
            expire_io_deadlines(r);
            return;
        }
    }
#else
    init_reactor_platform(r);
    if (r->iocp && r->io_wait_count > 0) {
        DWORD iocp_wait = (wait_ms < 0) ? INFINITE : (DWORD)wait_ms;
        DWORD bytes = 0;
        ULONG_PTR key = 0;
        LPOVERLAPPED ov = NULL;
        if (GetQueuedCompletionStatus(r->iocp, &bytes, &key, &ov, iocp_wait) && key != 0) {
            SOCKET ready_sock = (SOCKET)key;
            FdWaitSlot* slot = find_fd_slot(r, (intptr_t)ready_sock);
            if (slot) {
                WSAPOLLFD pfd;
                pfd.fd = ready_sock;
                pfd.events = (slot->readers ? POLLIN : 0) | (slot->writers ? POLLOUT : 0);
                pfd.revents = 0;
                if (pfd.events != 0 && WSAPoll(&pfd, 1, 0) > 0) {
                    SHORT rev = pfd.revents;
                    int has_err = (rev & (POLLERR | POLLNVAL)) != 0;
                    int is_hup = (rev & POLLHUP) != 0;
                    int res = has_err ? -1 : 1;
                    if ((has_err || is_hup || (rev & POLLIN)) && slot->readers) {
                        wake_slot_waiters(r, slot, 0, res);
                    }
                    if ((has_err || is_hup || (rev & POLLOUT)) && slot->writers) {
                        wake_slot_waiters(r, slot, 1, res);
                    }
                }
            }
        }
        expire_io_deadlines(r);
        return;
    }
#endif
    if (wait_ms > 0) {
        pace_time_sleep_ms(wait_ms);
    }
    expire_io_deadlines(r);
}

static inline int platform_can_run_fiber(PaceFiber* f) {
#ifndef PACE_USE_WIN_FIBERS
    return f && f->ctx;
#else
    return f && f->win_fiber;
#endif
}

static inline void platform_switch_to_fiber(PaceReactorState* r, PaceFiber* f) {
#ifndef PACE_USE_WIN_FIBERS
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(&r->main_asan_fake_stack, f->stack, FIBER_STACK_SIZE);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(&r->main_loop_ctx, f->ctx);
#else
    swapcontext(&r->main_loop_ctx, f->ctx);
#endif
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(r->main_asan_fake_stack, NULL, NULL);
#endif
#else
    (void)r;
    SwitchToFiber(f->win_fiber);
#endif
}

static inline int platform_can_yield_current(void) {
#ifndef PACE_USE_WIN_FIBERS
    return current_fiber && current_fiber->ctx;
#else
    return current_fiber != NULL;
#endif
}

static inline void platform_yield_to_main(PaceReactorState* r) {
#ifndef PACE_USE_WIN_FIBERS
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(&current_fiber->asan_fake_stack, NULL, 0);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(current_fiber->ctx, &r->main_loop_ctx);
#else
    swapcontext(current_fiber->ctx, &r->main_loop_ctx);
#endif
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(current_fiber->asan_fake_stack, NULL, NULL);
#endif
#else
    SwitchToFiber(r->main_loop_fiber);
#endif
}

void pace_event_loop_init(void) {
    PaceReactorState* r = get_reactor();
    r->ready_queue_head = NULL;
    r->ready_queue_tail = NULL;
    r->sleep_queue = NULL;
    current_fiber = NULL;
#ifdef PACE_USE_WIN_FIBERS
    ensure_main_fiber(r);
#endif
}

void pace_event_loop_cleanup(void) {
    PaceReactorState* r = tls_reactor;
    if (!r) return;
    current_fiber = NULL;
    if (r->is_main) {
        drain_fiber_ctx_pool(r);
        free_fd_wait_slots(r);
        return;
    }
    tls_reactor = NULL;
    reactor_release(r);
}

static int fiber_wait_still_blocked(PaceFiber* f, long long* wait_ms_io) {
    PaceFiber* w = f->waiting_on;
    if (!w || is_external_wait(w)) return 0;
    if (fiber_is_done(&w->is_done)) return 0;
    if (w->is_sleep == 2 && w->sleep_ms > 0) {
        long long rem = w->sleep_ms - current_time_ms();
        if (rem <= 0) return 0;
        if (wait_ms_io && (*wait_ms_io < 0 || rem < *wait_ms_io)) {
            *wait_ms_io = rem;
        }
    }
    return 1;
}

void* pace_await_fiber(void* fiber_ptr) {
    if (!fiber_ptr) return NULL;
    PaceReactorState* r = get_reactor();
#ifdef PACE_USE_WIN_FIBERS
    ensure_main_fiber(r);
#endif
    PaceFiber* target = (PaceFiber*)fiber_ptr;

    if (fiber_is_awaited(&target->awaited)) {
        if (target->result_is_arc && target->result) {
            pace_retain_fast(target->result);
        }
        return target->result;
    }

    if (!fiber_is_done(&target->is_done)) {
        if (in_actor_worker) {
            PaceReactorState* owner = target->owner ? target->owner : get_main_reactor();
            while (!fiber_is_done(&target->is_done)) {
                platform_wait_cond_reactor(owner, &target->is_done, -1);
            }
            fiber_set_awaited(&target->awaited);
            if (target->result_is_arc && target->result) {
                pace_retain_fast(target->result);
            }
            return target->result;
        }
        if (platform_can_yield_current()) {
            current_fiber->waiting_on = target;
            platform_yield_to_main(r);
        } else {
            PaceFiber* first_blocked = NULL;
            uint64_t blocked_epoch = 0;
            while (!fiber_is_done(&target->is_done)) {
                drain_pending_fibers(r);
                pace_check_sleep_queue(r);
                expire_notify_deadlines(r);
                PaceFiber* next_f = dequeue_fiber(r);
                if (platform_can_run_fiber(next_f)) {
                    if (fiber_wait_still_blocked(next_f, NULL)) {
                        enqueue_fiber(r, next_f);
                        if (!first_blocked) {
                            first_blocked = next_f;
                            blocked_epoch = platform_read_sched_epoch_reactor(r);
                        } else if (first_blocked == next_f) {
                            long long wait_ms = -1;
                            if (r->sleep_queue) {
                                wait_ms = r->sleep_queue->wakeup_time_ms - current_time_ms();
                                if (wait_ms < 0) wait_ms = 0;
                            }
                            wait_ms = next_notify_deadline_wait(r, wait_ms);
                            fiber_wait_still_blocked(next_f, &wait_ms);
                            if (r->io_wait_count > 0) {
                                poll_io_reactor(r, wait_ms);
                            } else {
                                platform_wait_cond_epoch_reactor(r, blocked_epoch, wait_ms);
                            }
                            first_blocked = NULL;
                        }
                        continue;
                    } else {
                        next_f->waiting_on = NULL;
                        first_blocked = NULL;
                    }
                    current_fiber = next_f;
                    platform_switch_to_fiber(r, next_f);
                    current_fiber = NULL;
                    if (fiber_is_done(&next_f->is_done)) {
                        reclaim_fiber_ctx(r, next_f);
                        pace_release_fast(next_f);
                    } else if (!is_external_wait(next_f->waiting_on)) {
                        enqueue_fiber(r, next_f);
                    }
                } else if (r->io_wait_count > 0) {
                    long long wait_ms = -1;
                    if (r->sleep_queue) {
                        wait_ms = r->sleep_queue->wakeup_time_ms - current_time_ms();
                        if (wait_ms < 0) wait_ms = 0;
                    }
                    wait_ms = next_notify_deadline_wait(r, wait_ms);
                    poll_io_reactor(r, wait_ms);
                } else if (r->sleep_queue || r->notify_deadline_head) {
                    long long wait_ms = -1;
                    if (r->sleep_queue) {
                        wait_ms = r->sleep_queue->wakeup_time_ms - current_time_ms();
                        if (wait_ms < 0) wait_ms = 0;
                    }
                    wait_ms = next_notify_deadline_wait(r, wait_ms);
                    if (wait_ms > 0) {
                        uint64_t ep = platform_read_sched_epoch_reactor(r);
                        drain_pending_fibers(r);
                        if (!r->ready_queue_head && r->io_wait_count == 0 && !fiber_is_done(&target->is_done)) {
                            platform_wait_cond_epoch_reactor(r, ep, wait_ms);
                        }
                    }
                } else {
                    uint64_t ep = platform_read_sched_epoch_reactor(r);
                    drain_pending_fibers(r);
                    if (!r->ready_queue_head && !r->sleep_queue && r->io_wait_count == 0 && !fiber_is_done(&target->is_done)) {
                        platform_wait_cond_epoch_reactor(r, ep, -1);
                    }
                }
            }
        }
    }

    void* result = target->result;
    fiber_set_awaited(&target->awaited);
    reclaim_fiber_ctx(r, target);
    if (target->result_is_arc && result) {
        pace_retain_fast(result);
    }
    return result;
}

void pace_event_loop_run(void) {
    PaceReactorState* r = get_reactor();
#ifdef PACE_USE_WIN_FIBERS
    ensure_main_fiber(r);
#endif
    PaceFiber* first_blocked = NULL;
    uint64_t blocked_epoch = 0;
    drain_pending_fibers(r);
    while (r->ready_queue_head || r->sleep_queue || r->io_wait_count > 0 || r->notify_wait_count > 0 || has_pending_fibers(r)) {
        drain_pending_fibers(r);
        pace_check_sleep_queue(r);
        expire_notify_deadlines(r);

        PaceFiber* f = dequeue_fiber(r);
        if (f) {
            if (fiber_wait_still_blocked(f, NULL)) {
                enqueue_fiber(r, f);
                if (!first_blocked) {
                    first_blocked = f;
                    blocked_epoch = platform_read_sched_epoch_reactor(r);
                } else if (first_blocked == f) {
                    long long wait_ms = -1;
                    if (r->sleep_queue) {
                        wait_ms = r->sleep_queue->wakeup_time_ms - current_time_ms();
                        if (wait_ms < 0) wait_ms = 0;
                    }
                    wait_ms = next_notify_deadline_wait(r, wait_ms);
                    fiber_wait_still_blocked(f, &wait_ms);
                    if (r->io_wait_count > 0) {
                        poll_io_reactor(r, wait_ms);
                    } else {
                        platform_wait_cond_epoch_reactor(r, blocked_epoch, wait_ms);
                    }
                    first_blocked = NULL;
                }
                continue;
            } else {
                f->waiting_on = NULL;
                first_blocked = NULL;
            }

            current_fiber = f;
            platform_switch_to_fiber(r, f);
            current_fiber = NULL;

            if (fiber_is_done(&f->is_done)) {
                reclaim_fiber_ctx(r, f);
                pace_release_fast(f);
            } else if (!is_external_wait(f->waiting_on)) {
                enqueue_fiber(r, f);
            }
        } else if (r->io_wait_count > 0) {
            long long wait_ms = -1;
            if (r->sleep_queue) {
                wait_ms = r->sleep_queue->wakeup_time_ms - current_time_ms();
                if (wait_ms < 0) wait_ms = 0;
            }
            wait_ms = next_notify_deadline_wait(r, wait_ms);
            poll_io_reactor(r, wait_ms);
        } else if (r->sleep_queue || r->notify_deadline_head) {
            long long wait_ms = -1;
            if (r->sleep_queue) {
                wait_ms = r->sleep_queue->wakeup_time_ms - current_time_ms();
                if (wait_ms < 0) wait_ms = 0;
            }
            wait_ms = next_notify_deadline_wait(r, wait_ms);
            if (wait_ms > 0) {
                uint64_t ep = platform_read_sched_epoch_reactor(r);
                drain_pending_fibers(r);
                if (!r->ready_queue_head && r->io_wait_count == 0) {
                    platform_wait_cond_epoch_reactor(r, ep, wait_ms);
                }
            }
        } else if (r->notify_wait_count > 0) {
            uint64_t ep = platform_read_sched_epoch_reactor(r);
            drain_pending_fibers(r);
            if (!r->ready_queue_head && !r->sleep_queue && r->io_wait_count == 0 && r->notify_wait_count > 0) {
                platform_wait_cond_epoch_reactor(r, ep, -1);
            }
        }
    }
}

void pace_fiber_set_result(void* fiber_ptr, void* result) {
    PaceFiber* target = (PaceFiber*)fiber_ptr;
    if (target) {
        target->result = result;
        target->result_is_arc = 0;
    }
}

void pace_fiber_set_current_result_arc(void* result, int is_arc) {
    if (current_fiber) {
        current_fiber->result = result;
        current_fiber->result_is_arc = is_arc;
    }
}

void pace_fiber_set_current_result(void* result) {
    pace_fiber_set_current_result_arc(result, 0);
}

#ifndef PACE_USE_WIN_FIBERS

// Trampoline to run fiber func
static void fiber_trampoline(void) {
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(NULL, NULL, NULL);
#endif
    PaceFiber* fiber = current_fiber;
    PaceReactorState* r = fiber->owner ? fiber->owner : get_reactor();
    fiber->func(fiber->arg);
    platform_notify_done_reactor(r, &fiber->is_done);
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(NULL, NULL, 0);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(fiber->ctx, &r->main_loop_ctx);
#else
    setcontext(&r->main_loop_ctx);
#endif
}

static void fiber_sleep_trampoline(void) {
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(NULL, NULL, NULL);
#endif
    PaceReactorState* r = current_fiber->owner ? current_fiber->owner : get_reactor();
    long long ms = current_fiber->sleep_ms;
    insert_sleep_entry(r, current_fiber, ms);

    // Prevent event loop from immediately re-enqueueing this fiber
    current_fiber->waiting_on = (void*)1;
    platform_yield_to_main(r);

    // Woken up
    current_fiber->waiting_on = NULL;
    platform_notify_done_reactor(r, &current_fiber->is_done);
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(NULL, NULL, 0);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(current_fiber->ctx, &r->main_loop_ctx);
#else
    setcontext(&r->main_loop_ctx);
#endif
}

static void init_fiber_platform_ctx(PaceReactorState* r, PaceFiber* fiber) {
    acquire_fiber_ctx(r, fiber);
#ifdef PACE_USE_ASM_CTX
    pace_ctx_make(
        fiber->ctx,
        fiber->stack,
        (char*)fiber->stack + FIBER_STACK_SIZE,
        fiber->stack_base,
        fiber->is_sleep ? fiber_sleep_trampoline : fiber_trampoline
    );
#else
    getcontext(fiber->ctx);
    fiber->ctx->uc_stack.ss_sp = fiber->stack;
    fiber->ctx->uc_stack.ss_size = FIBER_STACK_SIZE;
    fiber->ctx->uc_link = &r->main_loop_ctx;
    makecontext(
        fiber->ctx,
        (void (*)())(fiber->is_sleep ? fiber_sleep_trampoline : fiber_trampoline),
        0
    );
#endif
}

#else // PACE_USE_WIN_FIBERS

static VOID CALLBACK win_fiber_trampoline(PVOID lpParameter) {
    PaceFiber* fiber = (PaceFiber*)lpParameter;
    PaceReactorState* r = fiber->owner ? fiber->owner : get_reactor();
    if (fiber->is_sleep) {
        insert_sleep_entry(r, fiber, fiber->sleep_ms);
        fiber->waiting_on = (void*)1;
        SwitchToFiber(r->main_loop_fiber);
        fiber->waiting_on = NULL;
    } else if (fiber->func) {
        fiber->func(fiber->arg);
    }
    platform_notify_done_reactor(r, &fiber->is_done);
    SwitchToFiber(r->main_loop_fiber);
}

static void init_fiber_platform_ctx(PaceReactorState* r, PaceFiber* fiber) {
    ensure_main_fiber(r);
    fiber->win_fiber = CreateFiber(FIBER_STACK_SIZE, win_fiber_trampoline, fiber);
    if (!fiber->win_fiber) {
        fprintf(stderr, "Fatal error: CreateFiber failed in init_fiber_platform_ctx\n");
        abort();
    }
}

#endif // PACE_USE_WIN_FIBERS

static void drain_pending_fibers(PaceReactorState* r) {
    if (!has_pending_fibers(r)) return;
    platform_sched_lock_reactor(r);
    PaceFiber* pending = r->pending_fiber_head;
#ifdef _MSC_VER
    r->pending_fiber_head = NULL;
#else
    __atomic_store_n(&r->pending_fiber_head, NULL, __ATOMIC_RELEASE);
#endif
    r->pending_fiber_tail = NULL;
    PaceFiber* woken = r->wake_fiber_head;
#ifdef _MSC_VER
    r->wake_fiber_head = NULL;
#else
    __atomic_store_n(&r->wake_fiber_head, NULL, __ATOMIC_RELEASE);
#endif
    r->wake_fiber_tail = NULL;
    platform_sched_unlock_reactor(r);
    while (pending) {
        PaceFiber* fiber = pending;
        pending = fiber->next;
        fiber->next = NULL;
        init_fiber_platform_ctx(r, fiber);
        enqueue_fiber(r, fiber);
    }
    while (woken) {
        PaceFiber* fiber = woken;
        woken = fiber->next;
        fiber->next = NULL;
        enqueue_fiber(r, fiber);
    }
}

static void* spawn_fiber_common(void (*func)(void*), void* arg, long long sleep_ms, int is_sleep) {
    PaceFiber* fiber = alloc_fiber_base();
    fiber->func = func;
    fiber->arg = arg;
    fiber->sleep_ms = sleep_ms;
    fiber->is_sleep = is_sleep;
    register_fiber(fiber);
    pace_retain_fast(fiber);

    if (in_actor_worker) {
        PaceReactorState* target = get_main_reactor();
        fiber->owner = target;
#ifndef PACE_USE_WIN_FIBERS
        fiber->ctx = NULL;
        fiber->stack = NULL;
        fiber->stack_base = NULL;
        fiber->stack_alloc_size = 0;
#else
        fiber->win_fiber = NULL;
#endif
        enqueue_pending_fiber(target, fiber);
        return fiber;
    }

    PaceReactorState* r = get_reactor();
    fiber->owner = r;
    init_fiber_platform_ctx(r, fiber);
    enqueue_fiber(r, fiber);
    return fiber;
}

void* pace_spawn_fiber(void (*func)(void*), void* arg) {
    return spawn_fiber_common(func, arg, 0, 0);
}

void* pace_sleep(long long ms) {
    return spawn_fiber_common(NULL, NULL, ms, 1);
}

// Cross-Platform Actor Thread Pool Implementation
typedef struct ThreadTask {
    struct PaceActorBase* actor;
    struct ThreadTask* next;
} ThreadTask;

static size_t worker_count = 0;
static ThreadTask* task_queue_head = NULL;
static ThreadTask* task_queue_tail = NULL;
static int pool_shutdown = 0;
static size_t configured_thread_count = 4;

#ifndef _WIN32
static pthread_t* worker_threads = NULL;
static pthread_mutex_t queue_mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t queue_cond = PTHREAD_COND_INITIALIZER;

static inline void actor_lock(pthread_mutex_t* m) { pthread_mutex_lock(m); }
static inline void actor_unlock(pthread_mutex_t* m) { pthread_mutex_unlock(m); }
static inline void actor_lock_destroy(pthread_mutex_t* m) { pthread_mutex_destroy(m); }
static inline void pool_lock(void) { pthread_mutex_lock(&queue_mutex); }
static inline void pool_unlock(void) { pthread_mutex_unlock(&queue_mutex); }
static inline void pool_wait(void) { pthread_cond_wait(&queue_cond, &queue_mutex); }
static inline void pool_signal(void) { pthread_cond_signal(&queue_cond); }
static inline void pool_broadcast(void) { pthread_cond_broadcast(&queue_cond); }
#else
static HANDLE* worker_threads = NULL;
static SRWLOCK queue_srw = SRWLOCK_INIT;
static CONDITION_VARIABLE queue_cv = CONDITION_VARIABLE_INIT;

static inline void actor_lock(pthread_mutex_t* m) { AcquireSRWLockExclusive((PSRWLOCK)m); }
static inline void actor_unlock(pthread_mutex_t* m) { ReleaseSRWLockExclusive((PSRWLOCK)m); }
static inline void actor_lock_destroy(pthread_mutex_t* m) { (void)m; }
static inline void pool_lock(void) { AcquireSRWLockExclusive(&queue_srw); }
static inline void pool_unlock(void) { ReleaseSRWLockExclusive(&queue_srw); }
static inline void pool_wait(void) { SleepConditionVariableSRW(&queue_cv, &queue_srw, INFINITE, 0); }
static inline void pool_signal(void) { WakeConditionVariable(&queue_cv); }
static inline void pool_broadcast(void) { WakeAllConditionVariable(&queue_cv); }
#endif

#ifndef _WIN32
static void* worker_thread_main(void* arg) {
#else
static DWORD WINAPI worker_thread_main(LPVOID arg) {
#endif
    (void)arg;
    in_actor_worker = 1;
    while (1) {
        pool_lock();
        while (!task_queue_head && !pool_shutdown) {
            pool_wait();
        }

        if (pool_shutdown && !task_queue_head) {
            pool_unlock();
            break;
        }

        ThreadTask* task = task_queue_head;
        task_queue_head = task->next;
        if (!task_queue_head) task_queue_tail = NULL;
        pool_unlock();

        if (task) {
            struct PaceActorBase* actor = task->actor;
            mi_free(task);

            while (1) {
                actor_lock(&actor->mailbox_mutex);
                struct PaceActorMessage* batch = actor->mailbox_head;
                if (!batch) {
                    actor->is_running = 0;
                    actor_unlock(&actor->mailbox_mutex);
                    break;
                }
                actor->mailbox_head = NULL;
                actor->mailbox_tail = NULL;
                actor_unlock(&actor->mailbox_mutex);

                while (batch) {
                    struct PaceActorMessage* msg = batch;
                    batch = msg->next;
                    current_fiber = (PaceFiber*)msg->future;
                    msg->func(msg->arg);
                    if (msg->future) {
                        PaceFiber* fut = (PaceFiber*)msg->future;
                        platform_notify_done_reactor(fut->owner ? fut->owner : get_main_reactor(), &fut->is_done);
                        pace_release_fast(msg->future);
                    }
                    current_fiber = NULL;
                    mi_free(msg);
                }
            }
            pace_release_fast(actor);
        }
    }
    pace_event_loop_cleanup();
#ifndef _WIN32
    return NULL;
#else
    return 0;
#endif
}

void pace_thread_pool_init(size_t num_threads) {
    configured_thread_count = (num_threads == 0) ? 4 : num_threads;
}

static void ensure_thread_pool_started(void) {
    if (worker_threads) return;
    pool_shutdown = 0;
    size_t count = (configured_thread_count == 0) ? 4 : configured_thread_count;
    worker_count = count;
#ifndef _WIN32
    worker_threads = (pthread_t*)pace_xmalloc(sizeof(pthread_t) * count);
    for (size_t i = 0; i < count; i++) {
        pthread_create(&worker_threads[i], NULL, worker_thread_main, NULL);
    }
#else
    worker_threads = (HANDLE*)pace_xmalloc(sizeof(HANDLE) * count);
    for (size_t i = 0; i < count; i++) {
        worker_threads[i] = CreateThread(NULL, 0, worker_thread_main, NULL, 0, NULL);
    }
#endif
}

static void pace_enqueue_actor_msg(
    struct PaceActorBase* actor,
    void (*func)(void*),
    void* arg,
    void* future
) {
    struct PaceActorMessage* msg = (struct PaceActorMessage*)pace_xmalloc(sizeof(struct PaceActorMessage));
    msg->func = func;
    msg->arg = arg;
    msg->future = future;
    msg->next = NULL;

    actor_lock(&actor->mailbox_mutex);
    if (actor->mailbox_tail) {
        actor->mailbox_tail->next = msg;
        actor->mailbox_tail = msg;
    } else {
        actor->mailbox_head = actor->mailbox_tail = msg;
    }

    int should_spawn = 0;
    if (!actor->is_running) {
        actor->is_running = 1;
        should_spawn = 1;
    }
    actor_unlock(&actor->mailbox_mutex);

    if (should_spawn) {
        pace_retain_fast(actor);
        ThreadTask* task = (ThreadTask*)pace_xmalloc(sizeof(ThreadTask));
        task->actor = actor;
        task->next = NULL;

        pool_lock();
        ensure_thread_pool_started();
        if (task_queue_tail) {
            task_queue_tail->next = task;
            task_queue_tail = task;
        } else {
            task_queue_head = task_queue_tail = task;
        }
        pool_signal();
        pool_unlock();
    }
}

void* pace_send_actor_message(void* actor_ptr, void (*func)(void*), void* arg) {
    struct PaceActorBase* actor = (struct PaceActorBase*)actor_ptr;

    PaceFiber* future = alloc_fiber_base();
    future->owner = get_reactor();
#ifndef PACE_USE_WIN_FIBERS
    future->ctx = NULL;
    future->stack = NULL;
    future->stack_base = NULL;
    future->stack_alloc_size = 0;
#else
    future->win_fiber = NULL;
#endif
    register_fiber(future);

    pace_retain_fast(future);
    pace_enqueue_actor_msg(actor, func, arg, future);
    return future;
}

void pace_actor_deinit_mailbox(void* actor_ptr) {
    struct PaceActorBase* actor = (struct PaceActorBase*)actor_ptr;
    if (!actor) return;
    actor_lock(&actor->mailbox_mutex);
    struct PaceActorMessage* msg = actor->mailbox_head;
    actor->mailbox_head = NULL;
    actor->mailbox_tail = NULL;
    actor_unlock(&actor->mailbox_mutex);
    while (msg) {
        struct PaceActorMessage* next = msg->next;
        if (msg->future) {
            pace_release_fast(msg->future);
        }
        mi_free(msg);
        msg = next;
    }
    actor_lock_destroy(&actor->mailbox_mutex);
}

void pace_send_actor_message_detached(void* actor_ptr, void (*func)(void*), void* arg) {
    pace_enqueue_actor_msg((struct PaceActorBase*)actor_ptr, func, arg, NULL);
}

void pace_thread_pool_shutdown(void) {
    if (worker_threads) {
        pool_lock();
        pool_shutdown = 1;
        pool_broadcast();
        pool_unlock();

        for (size_t i = 0; i < worker_count; i++) {
#ifndef _WIN32
            pthread_join(worker_threads[i], NULL);
#else
            if (worker_threads[i]) {
                WaitForSingleObject(worker_threads[i], INFINITE);
                CloseHandle(worker_threads[i]);
            }
#endif
        }

        mi_free(worker_threads);
        worker_threads = NULL;
        worker_count = 0;
    }

    cleanup_all_fibers();
}

void pace_fiber_yield_ms(int64_t ms) {
    if (ms < 0) ms = 0;
    PaceReactorState* r = get_reactor();
#ifdef PACE_USE_WIN_FIBERS
    ensure_main_fiber(r);
#endif
    if (current_fiber && platform_can_yield_current()) {
        insert_sleep_entry(r, current_fiber, ms > 0 ? ms : 1);
        current_fiber->waiting_on = (void*)1;
        platform_yield_to_main(r);
        current_fiber->waiting_on = NULL;
    } else {
        pace_time_sleep_ms(ms > 0 ? ms : 1);
    }
}

void pace_reactor_forget_fd(intptr_t fd) {
    PaceReactorState* r = get_reactor();
    FdWaitSlot* slot = find_fd_slot(r, fd);
    if (!slot) return;
#ifdef __linux__
    if (slot->epoll_registered && r->epoll_fd >= 0) {
        epoll_ctl(r->epoll_fd, EPOLL_CTL_DEL, (int)fd, NULL);
    }
#endif
    slot->epoll_registered = 0;
    wake_slot_waiters(r, slot, 0, -1);
    wake_slot_waiters(r, slot, 1, -1);
}

int pace_fiber_wait_io(intptr_t fd, int for_write, int64_t timeout_ms) {
    PaceReactorState* r = get_reactor();
#ifdef PACE_USE_WIN_FIBERS
    ensure_main_fiber(r);
#endif
    if (current_fiber && platform_can_yield_current()) {
        init_reactor_platform(r);
        IoWaitEntry entry;
        entry.fiber = current_fiber;
        entry.fd = fd;
        entry.for_write = for_write;
        entry.deadline_ms = (timeout_ms >= 0) ? (current_time_ms() + timeout_ms) : -1;
        entry.result = 0;
        entry.next = NULL;
        entry.deadline_next = NULL;
        FdWaitSlot* slot = get_or_create_fd_slot(r, fd);
        if (for_write) {
            entry.next = slot->writers;
            slot->writers = &entry;
        } else {
            entry.next = slot->readers;
            slot->readers = &entry;
        }
        r->io_wait_count++;
        if (entry.deadline_ms >= 0) {
            entry.deadline_next = r->io_deadline_head;
            r->io_deadline_head = &entry;
        }
#ifdef __linux__
        if (r->epoll_fd >= 0) {
            ensure_epoll_registered(r, slot);
        }
#elif defined(__APPLE__)
        if (r->kq_fd >= 0) {
            arm_kqueue_fd(r, (int)fd);
        }
#elif defined(_WIN32)
        WinIocpWaitCtx win_ctx;
        win_ctx.iocp = r->iocp;
        win_ctx.fd = fd;
        entry.wsa_event = WSACreateEvent();
        entry.wait_handle = NULL;
        if (entry.wsa_event != WSA_INVALID_EVENT) {
            long ev_mask = for_write ? (FD_WRITE | FD_CONNECT | FD_CLOSE) : (FD_READ | FD_ACCEPT | FD_CLOSE);
            WSAEventSelect((SOCKET)fd, entry.wsa_event, ev_mask);
            RegisterWaitForSingleObject(
                &entry.wait_handle,
                entry.wsa_event,
                win_iocp_wait_cb,
                &win_ctx,
                INFINITE,
                WT_EXECUTEONLYONCE
            );
        }
#endif
        current_fiber->waiting_on = (void*)2;
        platform_yield_to_main(r);
        current_fiber->waiting_on = NULL;
#ifdef _WIN32
        if (entry.wait_handle) {
            UnregisterWaitEx(entry.wait_handle, INVALID_HANDLE_VALUE);
        }
        if (entry.wsa_event != WSA_INVALID_EVENT) {
            WSAEventSelect((SOCKET)fd, entry.wsa_event, 0);
            WSACloseEvent(entry.wsa_event);
        }
#endif
        return entry.result;
    }
    return 0;
}

int pace_in_fiber(void) {
    return (!in_actor_worker && platform_can_yield_current()) ? 1 : 0;
}

typedef struct PaceBlockingReq {
    PaceFiber token;
    PaceReactorState* owner;
    void (*fn)(void*);
    void (*cleanup)(void*);
    void* ctx;
#ifdef _WIN32
    CRITICAL_SECTION mu;
#else
    pthread_mutex_t mu;
#endif
    int refcount;
    int abandoned;
} PaceBlockingReq;

static void blocking_req_release(PaceBlockingReq* req, int run_cleanup) {
    int free_now = 0;
    int do_cleanup = 0;
#ifdef _WIN32
    EnterCriticalSection(&req->mu);
    if (run_cleanup && req->abandoned && req->cleanup) {
        do_cleanup = 1;
    }
    req->refcount--;
    free_now = (req->refcount == 0);
    LeaveCriticalSection(&req->mu);
#else
    pthread_mutex_lock(&req->mu);
    if (run_cleanup && req->abandoned && req->cleanup) {
        do_cleanup = 1;
    }
    req->refcount--;
    free_now = (req->refcount == 0);
    pthread_mutex_unlock(&req->mu);
#endif
    if (do_cleanup) {
        req->cleanup(req->ctx);
    }
    if (free_now) {
#ifdef _WIN32
        DeleteCriticalSection(&req->mu);
#else
        pthread_mutex_destroy(&req->mu);
#endif
        mi_free(req);
    }
}

#ifdef _WIN32
static DWORD WINAPI blocking_req_worker(LPVOID arg) {
#else
static void* blocking_req_worker(void* arg) {
#endif
    PaceBlockingReq* req = (PaceBlockingReq*)arg;
    req->fn(req->ctx);
    PaceReactorState* owner = req->owner;
    platform_notify_done_reactor(owner, &req->token.is_done);
    reactor_release(owner);
    blocking_req_release(req, 1);
#ifdef _WIN32
    return 0;
#else
    return NULL;
#endif
}

int pace_fiber_run_blocking(void (*fn)(void*), void (*cleanup)(void*), void* ctx, int64_t timeout_ms) {
    if (!current_fiber || !platform_can_yield_current()) {
        fn(ctx);
        return 1;
    }
    PaceReactorState* r = get_reactor();
    init_reactor_platform(r);
    PaceBlockingReq* req = (PaceBlockingReq*)pace_xmalloc(sizeof(PaceBlockingReq));
    memset(req, 0, sizeof(PaceBlockingReq));
    req->owner = r;
    reactor_retain(r);
    req->fn = fn;
    req->cleanup = cleanup;
    req->ctx = ctx;
    req->refcount = 2;
    if (timeout_ms >= 0) {
        long long deadline = current_time_ms() + (timeout_ms > 0 ? timeout_ms : 1);
        req->token.is_sleep = 2;
        req->token.sleep_ms = deadline > 0 ? deadline : 1;
    }
#ifdef _WIN32
    InitializeCriticalSection(&req->mu);
    HANDLE h = CreateThread(NULL, 0, blocking_req_worker, req, 0, NULL);
    if (!h) {
        DeleteCriticalSection(&req->mu);
        reactor_release(r);
        mi_free(req);
        fn(ctx);
        return 1;
    }
    CloseHandle(h);
#else
    pthread_mutex_init(&req->mu, NULL);
    pthread_attr_t attr;
    pthread_attr_init(&attr);
    pthread_attr_setdetachstate(&attr, PTHREAD_CREATE_DETACHED);
    pthread_t th;
    int rc = pthread_create(&th, &attr, blocking_req_worker, req);
    pthread_attr_destroy(&attr);
    if (rc != 0) {
        pthread_mutex_destroy(&req->mu);
        reactor_release(r);
        mi_free(req);
        fn(ctx);
        return 1;
    }
#endif
    current_fiber->waiting_on = &req->token;
    platform_yield_to_main(r);
    current_fiber->waiting_on = NULL;
    int completed = fiber_is_done(&req->token.is_done) ? 1 : 0;
    if (!completed) {
#ifdef _WIN32
        EnterCriticalSection(&req->mu);
        req->abandoned = 1;
        LeaveCriticalSection(&req->mu);
#else
        pthread_mutex_lock(&req->mu);
        req->abandoned = 1;
        pthread_mutex_unlock(&req->mu);
#endif
    }
    blocking_req_release(req, 0);
    return completed;
}

typedef struct ReactorWorkerStart {
    void (*entry)(void*);
    void* arg;
    int64_t worker_id;
} ReactorWorkerStart;

int64_t pace_reactor_worker_id(void) {
    return tls_worker_id;
}

#ifdef _WIN32
static DWORD WINAPI reactor_worker_thread_main(LPVOID param) {
    ReactorWorkerStart* start = (ReactorWorkerStart*)param;
    tls_worker_id = start->worker_id;
    pace_event_loop_init();
    start->entry(start->arg);
    pace_event_loop_run();
    pace_event_loop_cleanup();
    return 0;
}
#else
static void* reactor_worker_thread_main(void* param) {
    ReactorWorkerStart* start = (ReactorWorkerStart*)param;
    tls_worker_id = start->worker_id;
    pace_event_loop_init();
    start->entry(start->arg);
    pace_event_loop_run();
    pace_event_loop_cleanup();
    return NULL;
}
#endif

void pace_reactor_run_workers(int64_t num_workers, void (*entry)(void*), void* arg) {
    if (!entry) return;
    int64_t prev_worker_id = tls_worker_id;
    tls_worker_id = 0;
    if (num_workers <= 1) {
        (void)get_reactor();
        entry(arg);
        pace_event_loop_run();
        tls_worker_id = prev_worker_id;
        return;
    }
    size_t extra = (size_t)(num_workers - 1);
    ReactorWorkerStart* starts = (ReactorWorkerStart*)pace_xmalloc(sizeof(ReactorWorkerStart) * extra);
#ifdef _WIN32
    HANDLE* threads = (HANDLE*)pace_xmalloc(sizeof(HANDLE) * extra);
    size_t started = 0;
    for (size_t i = 0; i < extra; i++) {
        starts[i].entry = entry;
        starts[i].arg = arg;
        starts[i].worker_id = (int64_t)(i + 1);
        HANDLE h = CreateThread(NULL, 0, reactor_worker_thread_main, &starts[i], 0, NULL);
        if (h) threads[started++] = h;
    }
    (void)get_reactor();
    entry(arg);
    pace_event_loop_run();
    for (size_t i = 0; i < started; i++) {
        WaitForSingleObject(threads[i], INFINITE);
        CloseHandle(threads[i]);
    }
    mi_free(threads);
#else
    pthread_t* threads = (pthread_t*)pace_xmalloc(sizeof(pthread_t) * extra);
    size_t started = 0;
    for (size_t i = 0; i < extra; i++) {
        starts[i].entry = entry;
        starts[i].arg = arg;
        starts[i].worker_id = (int64_t)(i + 1);
        if (pthread_create(&threads[started], NULL, reactor_worker_thread_main, &starts[i]) == 0) {
            started++;
        }
    }
    (void)get_reactor();
    entry(arg);
    pace_event_loop_run();
    for (size_t i = 0; i < started; i++) {
        pthread_join(threads[i], NULL);
    }
    mi_free(threads);
#endif
    mi_free(starts);
    tls_worker_id = prev_worker_id;
}

typedef struct PaceRuntimeClosure {
    void* func;
    void* env;
} PaceRuntimeClosure;

static void pace_run_closure_trampoline(void* arg) {
    PaceRuntimeClosure* c = (PaceRuntimeClosure*)arg;
    if (c && c->func) {
        ((void (*)(void*))c->func)(c->env);
    }
}

void pace_reactor_run_workers_closure(int64_t num_workers, void* closure_ptr) {
    if (!closure_ptr) return;
    pace_retain_fast(closure_ptr);
    pace_reactor_run_workers(num_workers, pace_run_closure_trampoline, closure_ptr);
    pace_release_fast(closure_ptr);
}

typedef struct PaceMutex {
#ifdef _WIN32
    CRITICAL_SECTION cs;
#else
    pthread_mutex_t mu;
#endif
} PaceMutex;

int64_t pace_mutex_new(void) {
    PaceMutex* m = (PaceMutex*)pace_xmalloc(sizeof(PaceMutex));
#ifdef _WIN32
    InitializeCriticalSection(&m->cs);
#else
    int rc = pthread_mutex_init(&m->mu, NULL);
    if (rc != 0) {
        mi_free(m);
        fprintf(stderr, "Fatal error: pthread_mutex_init failed in pace_mutex_new (%d)\n", rc);
        abort();
    }
#endif
    return (int64_t)(intptr_t)m;
}

void pace_mutex_lock(int64_t handle) {
    if (!handle) return;
    PaceMutex* m = (PaceMutex*)(intptr_t)handle;
#ifdef _WIN32
    EnterCriticalSection(&m->cs);
#else
    pthread_mutex_lock(&m->mu);
#endif
}

void pace_mutex_unlock(int64_t handle) {
    if (!handle) return;
    PaceMutex* m = (PaceMutex*)(intptr_t)handle;
#ifdef _WIN32
    LeaveCriticalSection(&m->cs);
#else
    pthread_mutex_unlock(&m->mu);
#endif
}

void pace_mutex_free(int64_t handle) {
    if (!handle) return;
    PaceMutex* m = (PaceMutex*)(intptr_t)handle;
#ifdef _WIN32
    DeleteCriticalSection(&m->cs);
#else
    pthread_mutex_destroy(&m->mu);
#endif
    mi_free(m);
}

typedef struct PaceNotifyWaiter {
    PaceNotifyWaitState* state;
    struct PaceNotifyWaiter* next;
    int linked;
} PaceNotifyWaiter;

typedef struct PaceNotify {
#ifdef _WIN32
    CRITICAL_SECTION cs;
#else
    pthread_mutex_t mu;
#endif
    volatile int64_t epoch;
    PaceNotifyWaiter* waiters;
} PaceNotify;

static inline void notify_lock(PaceNotify* n) {
#ifdef _WIN32
    EnterCriticalSection(&n->cs);
#else
    pthread_mutex_lock(&n->mu);
#endif
}

static inline void notify_unlock(PaceNotify* n) {
#ifdef _WIN32
    LeaveCriticalSection(&n->cs);
#else
    pthread_mutex_unlock(&n->mu);
#endif
}

static inline int64_t notify_load_epoch(PaceNotify* n) {
#ifdef _MSC_VER
    return n->epoch;
#else
    return __atomic_load_n(&n->epoch, __ATOMIC_ACQUIRE);
#endif
}

static inline void notify_signal_waiter(PaceNotifyWaitState* st) {
    if (!notify_try_claim_wake(&st->woken)) return;
    if (st->is_fiber) {
        enqueue_wake_fiber(st->owner, st->fiber);
    } else {
#ifdef _WIN32
        EnterCriticalSection(&st->wait_cs);
        WakeAllConditionVariable(&st->wait_cv);
        LeaveCriticalSection(&st->wait_cs);
#else
        pthread_mutex_lock(&st->wait_mu);
        pthread_cond_broadcast(&st->wait_cv);
        pthread_mutex_unlock(&st->wait_mu);
#endif
    }
}

static void notify_unlink_waiter(PaceNotify* n, PaceNotifyWaiter* target) {
    notify_lock(n);
    if (target->linked) {
        PaceNotifyWaiter** pp = &n->waiters;
        while (*pp) {
            if (*pp == target) {
                *pp = target->next;
                break;
            }
            pp = &(*pp)->next;
        }
        target->next = NULL;
        target->linked = 0;
    }
    notify_unlock(n);
}

static void notify_wait_state_init(PaceNotifyWaitState* st, int is_fiber, PaceReactorState* r, int64_t timeout_ms) {
    memset(st, 0, sizeof(*st));
    st->is_fiber = is_fiber;
    st->owner = r;
    st->fiber = is_fiber ? current_fiber : NULL;
    st->deadline_ms = (timeout_ms >= 0) ? (current_time_ms() + timeout_ms) : -1;
    if (!is_fiber) {
#ifdef _WIN32
        InitializeCriticalSection(&st->wait_cs);
        InitializeConditionVariable(&st->wait_cv);
#else
        pthread_mutex_init(&st->wait_mu, NULL);
#ifdef __APPLE__
        pthread_cond_init(&st->wait_cv, NULL);
#else
        pthread_condattr_t attr;
        pthread_condattr_init(&attr);
        pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
        pthread_cond_init(&st->wait_cv, &attr);
        pthread_condattr_destroy(&attr);
#endif
#endif
    }
}

static void notify_wait_state_destroy(PaceNotifyWaitState* st) {
    if (!st->is_fiber) {
#ifdef _WIN32
        DeleteCriticalSection(&st->wait_cs);
#else
        pthread_cond_destroy(&st->wait_cv);
        pthread_mutex_destroy(&st->wait_mu);
#endif
    }
}

static void notify_wait_os_thread(PaceNotifyWaitState* st, int64_t timeout_ms) {
#ifdef _WIN32
    EnterCriticalSection(&st->wait_cs);
    while (!notify_is_woken(&st->woken)) {
        if (timeout_ms < 0) {
            SleepConditionVariableCS(&st->wait_cv, &st->wait_cs, INFINITE);
        } else {
            long long rem = st->deadline_ms - current_time_ms();
            if (rem <= 0) {
                if (notify_try_claim_wake(&st->woken)) st->timed_out = 1;
                break;
            }
            SleepConditionVariableCS(&st->wait_cv, &st->wait_cs, (DWORD)rem);
        }
    }
    LeaveCriticalSection(&st->wait_cs);
#else
    pthread_mutex_lock(&st->wait_mu);
    while (!notify_is_woken(&st->woken)) {
        if (timeout_ms < 0) {
            pthread_cond_wait(&st->wait_cv, &st->wait_mu);
        } else {
            long long rem = st->deadline_ms - current_time_ms();
            if (rem <= 0) {
                if (notify_try_claim_wake(&st->woken)) st->timed_out = 1;
                break;
            }
#ifdef __APPLE__
            struct timespec rel;
            rel.tv_sec = rem / 1000;
            rel.tv_nsec = (rem % 1000) * 1000000L;
            pthread_cond_timedwait_relative_np(&st->wait_cv, &st->wait_mu, &rel);
#else
            struct timespec ts;
            clock_gettime(CLOCK_MONOTONIC, &ts);
            ts.tv_sec += rem / 1000;
            ts.tv_nsec += (rem % 1000) * 1000000L;
            if (ts.tv_nsec >= 1000000000L) {
                ts.tv_sec += 1;
                ts.tv_nsec -= 1000000000L;
            }
            pthread_cond_timedwait(&st->wait_cv, &st->wait_mu, &ts);
#endif
        }
    }
    pthread_mutex_unlock(&st->wait_mu);
#endif
}

int64_t pace_notify_new(void) {
    PaceNotify* n = (PaceNotify*)pace_xmalloc(sizeof(PaceNotify));
    n->epoch = 0;
    n->waiters = NULL;
#ifdef _WIN32
    InitializeCriticalSection(&n->cs);
#else
    int rc = pthread_mutex_init(&n->mu, NULL);
    if (rc != 0) {
        mi_free(n);
        fprintf(stderr, "Fatal error: pthread_mutex_init failed in pace_notify_new (%d)\n", rc);
        abort();
    }
#endif
    return (int64_t)(intptr_t)n;
}

void pace_notify_free(int64_t handle) {
    if (!handle) return;
    PaceNotify* n = (PaceNotify*)(intptr_t)handle;
    pace_notify_wake(handle);
#ifdef _WIN32
    DeleteCriticalSection(&n->cs);
#else
    pthread_mutex_destroy(&n->mu);
#endif
    mi_free(n);
}

int64_t pace_notify_epoch(int64_t handle) {
    if (!handle) return 0;
    return notify_load_epoch((PaceNotify*)(intptr_t)handle);
}

void pace_notify_wake(int64_t handle) {
    if (!handle) return;
    PaceNotify* n = (PaceNotify*)(intptr_t)handle;
    notify_lock(n);
#ifdef _MSC_VER
    n->epoch++;
#else
    __atomic_fetch_add(&n->epoch, 1, __ATOMIC_RELEASE);
#endif
    PaceNotifyWaiter* list = n->waiters;
    n->waiters = NULL;
    while (list) {
        PaceNotifyWaiter* w = list;
        list = w->next;
        w->next = NULL;
        w->linked = 0;
        notify_signal_waiter(w->state);
    }
    notify_unlock(n);
}

static int pace_notify_wait_impl(
    PaceNotify** notifies,
    const int64_t* epochs,
    size_t count,
    int64_t timeout_ms
) {
    if (count == 0) return 0;
    for (size_t i = 0; i < count; i++) {
        if (notifies[i] && notify_load_epoch(notifies[i]) != epochs[i]) {
            return 1;
        }
    }
    if (timeout_ms == 0) return 0;

    int is_fiber = (!in_actor_worker && platform_can_yield_current()) ? 1 : 0;
    PaceReactorState* r = get_reactor();
#ifdef PACE_USE_WIN_FIBERS
    if (is_fiber) ensure_main_fiber(r);
#endif

    PaceNotifyWaiter stack_waiters[16];
    PaceNotifyWaiter* waiters = (count <= 16)
        ? stack_waiters
        : (PaceNotifyWaiter*)pace_xmalloc(sizeof(PaceNotifyWaiter) * count);

    PaceNotifyWaitState st;
    notify_wait_state_init(&st, is_fiber, r, timeout_ms);

    int already_changed = 0;
    size_t registered = 0;
    for (size_t i = 0; i < count; i++) {
        PaceNotify* n = notifies[i];
        waiters[i].state = &st;
        waiters[i].next = NULL;
        waiters[i].linked = 0;
        if (!n) {
            registered++;
            continue;
        }
        notify_lock(n);
        if (notify_load_epoch(n) != epochs[i]) {
            notify_unlock(n);
            already_changed = 1;
            break;
        }
        waiters[i].next = n->waiters;
        n->waiters = &waiters[i];
        waiters[i].linked = 1;
        notify_unlock(n);
        registered++;
    }

    if (!already_changed) {
        if (is_fiber) {
            r->notify_wait_count++;
            if (st.deadline_ms >= 0) {
                st.deadline_next = r->notify_deadline_head;
                r->notify_deadline_head = &st;
                st.in_deadline_list = 1;
            }
            current_fiber->waiting_on = (void*)3;
            platform_yield_to_main(r);
            current_fiber->waiting_on = NULL;
            remove_notify_deadline_entry(r, &st);
            if (r->notify_wait_count > 0) r->notify_wait_count--;
        } else {
            notify_wait_os_thread(&st, timeout_ms);
        }
    }

    for (size_t i = 0; i < registered; i++) {
        if (notifies[i] && waiters[i].linked) {
            notify_unlink_waiter(notifies[i], &waiters[i]);
        }
    }

    int result = (already_changed || !st.timed_out) ? 1 : 0;
    notify_wait_state_destroy(&st);
    if (waiters != stack_waiters) {
        mi_free(waiters);
    }
    return result;
}

int pace_notify_wait(int64_t handle, int64_t expected_epoch, int64_t timeout_ms) {
    if (!handle) return 0;
    PaceNotify* n = (PaceNotify*)(intptr_t)handle;
    return pace_notify_wait_impl(&n, &expected_epoch, 1, timeout_ms);
}

int pace_notify_wait_many(PaceList* handles, PaceList* epochs, int64_t timeout_ms) {
    if (!handles || !epochs) return 0;
    int64_t n_handles = pace_list_len(handles);
    int64_t n_epochs = pace_list_len(epochs);
    size_t count = (size_t)((n_handles < n_epochs) ? n_handles : n_epochs);
    if (count == 0) return 0;

    PaceNotify* stack_n[16];
    int64_t stack_e[16];
    PaceNotify** notifies = (count <= 16)
        ? stack_n
        : (PaceNotify**)pace_xmalloc(sizeof(PaceNotify*) * count);
    int64_t* ep_arr = (count <= 16)
        ? stack_e
        : (int64_t*)pace_xmalloc(sizeof(int64_t) * count);

    for (size_t i = 0; i < count; i++) {
        notifies[i] = (PaceNotify*)(intptr_t)pace_list_get(handles, (int64_t)i);
        ep_arr[i] = (int64_t)(intptr_t)pace_list_get(epochs, (int64_t)i);
    }

    int res = pace_notify_wait_impl(notifies, ep_arr, count, timeout_ms);
    if (notifies != stack_n) mi_free(notifies);
    if (ep_arr != stack_e) mi_free(ep_arr);
    return res;
}

#if defined(__APPLE__) && !defined(PACE_USE_ASM_CTX)
#pragma GCC diagnostic pop
#endif
