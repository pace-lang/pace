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

#ifndef _WIN32
#include <pthread.h>
#if defined(__x86_64__) || defined(_M_X64) || defined(__aarch64__)
#define PACE_USE_ASM_CTX 1
#if defined(__x86_64__) || defined(_M_X64)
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
static inline void pace_ctx_make(PaceContext* ctx, void* stack_top, void (*entry)(void)) {
    memset(ctx, 0, sizeof(*ctx));
    uintptr_t sp = (uintptr_t)stack_top & ~(uintptr_t)15;
#if defined(__x86_64__) || defined(_M_X64)
    sp -= sizeof(uintptr_t);
    *(uintptr_t*)sp = 0;
    ctx->rsp = (uint64_t)sp;
    ctx->rip = (uint64_t)(uintptr_t)entry;
#elif defined(__aarch64__)
    ctx->sp = (uint64_t)sp;
    ctx->x30 = (uint64_t)(uintptr_t)entry;
#endif
}
#else
#ifdef __APPLE__
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
#endif
#include <ucontext.h>
typedef ucontext_t PaceContext;
#endif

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

static pthread_mutex_t all_fibers_mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_mutex_t sched_mutex = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t sched_cond = PTHREAD_COND_INITIALIZER;
static uint64_t sched_notify_epoch = 0;
#ifdef __linux__
static int reactor_epoll_fd = -1;
static int reactor_wake_fd = -1;
static pthread_once_t reactor_once = PTHREAD_ONCE_INIT;

static void init_reactor(void) {
    reactor_epoll_fd = epoll_create1(EPOLL_CLOEXEC);
    reactor_wake_fd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    if (reactor_epoll_fd >= 0 && reactor_wake_fd >= 0) {
        struct epoll_event ev;
        ev.events = EPOLLIN;
        ev.data.fd = -1;
        epoll_ctl(reactor_epoll_fd, EPOLL_CTL_ADD, reactor_wake_fd, &ev);
    }
}
#elif defined(__APPLE__)
static int reactor_kq_fd = -1;
static pthread_once_t reactor_once = PTHREAD_ONCE_INIT;

static void init_reactor(void) {
    reactor_kq_fd = kqueue();
    if (reactor_kq_fd >= 0) {
        struct kevent kev;
        EV_SET(&kev, 1, EVFILT_USER, EV_ADD | EV_CLEAR, 0, 0, NULL);
        kevent(reactor_kq_fd, &kev, 1, NULL, 0, NULL);
    }
}
#endif
#ifndef __APPLE__
static pthread_once_t sched_cond_once = PTHREAD_ONCE_INIT;

static void init_sched_cond(void) {
    pthread_condattr_t attr;
    pthread_condattr_init(&attr);
    pthread_condattr_setclock(&attr, CLOCK_MONOTONIC);
    pthread_cond_init(&sched_cond, &attr);
    pthread_condattr_destroy(&attr);
}
#endif

static inline void lock_all_fibers(void) {
    pthread_mutex_lock(&all_fibers_mutex);
}

static inline void unlock_all_fibers(void) {
    pthread_mutex_unlock(&all_fibers_mutex);
}

static long long current_time_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void platform_wait_cond(volatile int* done_flag, long long timeout_ms) {
#ifndef __APPLE__
    pthread_once(&sched_cond_once, init_sched_cond);
#endif
    pthread_mutex_lock(&sched_mutex);
    if (!done_flag || !fiber_is_done(done_flag)) {
        if (timeout_ms < 0) {
            if (done_flag) {
                while (!fiber_is_done(done_flag)) {
                    pthread_cond_wait(&sched_cond, &sched_mutex);
                }
            } else {
                pthread_cond_wait(&sched_cond, &sched_mutex);
            }
        } else if (timeout_ms > 0) {
#ifdef __APPLE__
            struct timespec rel;
            rel.tv_sec = timeout_ms / 1000;
            rel.tv_nsec = (timeout_ms % 1000) * 1000000L;
            pthread_cond_timedwait_relative_np(&sched_cond, &sched_mutex, &rel);
#else
            struct timespec ts;
            clock_gettime(CLOCK_MONOTONIC, &ts);
            ts.tv_sec += timeout_ms / 1000;
            ts.tv_nsec += (timeout_ms % 1000) * 1000000L;
            if (ts.tv_nsec >= 1000000000L) {
                ts.tv_sec += 1;
                ts.tv_nsec -= 1000000000L;
            }
            pthread_cond_timedwait(&sched_cond, &sched_mutex, &ts);
#endif
        }
    }
    pthread_mutex_unlock(&sched_mutex);
}

static uint64_t platform_read_sched_epoch(void) {
#ifndef __APPLE__
    pthread_once(&sched_cond_once, init_sched_cond);
#endif
    pthread_mutex_lock(&sched_mutex);
    uint64_t ep = sched_notify_epoch;
    pthread_mutex_unlock(&sched_mutex);
    return ep;
}

static void platform_wait_cond_epoch(uint64_t expected_epoch, long long timeout_ms) {
#ifndef __APPLE__
    pthread_once(&sched_cond_once, init_sched_cond);
#endif
    pthread_mutex_lock(&sched_mutex);
    if (sched_notify_epoch == expected_epoch) {
        if (timeout_ms < 0) {
            while (sched_notify_epoch == expected_epoch) {
                pthread_cond_wait(&sched_cond, &sched_mutex);
            }
        } else if (timeout_ms > 0) {
#ifdef __APPLE__
            struct timespec rel;
            rel.tv_sec = timeout_ms / 1000;
            rel.tv_nsec = (timeout_ms % 1000) * 1000000L;
            pthread_cond_timedwait_relative_np(&sched_cond, &sched_mutex, &rel);
#else
            struct timespec ts;
            clock_gettime(CLOCK_MONOTONIC, &ts);
            ts.tv_sec += timeout_ms / 1000;
            ts.tv_nsec += (timeout_ms % 1000) * 1000000L;
            if (ts.tv_nsec >= 1000000000L) {
                ts.tv_sec += 1;
                ts.tv_nsec -= 1000000000L;
            }
            pthread_cond_timedwait(&sched_cond, &sched_mutex, &ts);
#endif
        }
    }
    pthread_mutex_unlock(&sched_mutex);
}

static inline void platform_wake_scheduler_locked(void) {
    sched_notify_epoch++;
    pthread_cond_broadcast(&sched_cond);
#ifdef __linux__
    if (reactor_wake_fd >= 0) {
        uint64_t one = 1;
        ssize_t unused = write(reactor_wake_fd, &one, sizeof(one));
        (void)unused;
    }
#elif defined(__APPLE__)
    if (reactor_kq_fd >= 0) {
        struct kevent kev;
        EV_SET(&kev, 1, EVFILT_USER, 0, NOTE_TRIGGER, 0, NULL);
        kevent(reactor_kq_fd, &kev, 1, NULL, 0, NULL);
    }
#endif
}

static inline void platform_notify_done(volatile int* done_flag) {
#ifndef __APPLE__
    pthread_once(&sched_cond_once, init_sched_cond);
#endif
    pthread_mutex_lock(&sched_mutex);
    fiber_set_done(done_flag);
    platform_wake_scheduler_locked();
    pthread_mutex_unlock(&sched_mutex);
}

static inline void platform_sched_lock(void) {
#ifndef __APPLE__
    pthread_once(&sched_cond_once, init_sched_cond);
#endif
    pthread_mutex_lock(&sched_mutex);
}

static inline void platform_sched_unlock(void) {
    pthread_mutex_unlock(&sched_mutex);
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

static CRITICAL_SECTION all_fibers_cs;
static CRITICAL_SECTION sched_cs;
static CONDITION_VARIABLE sched_cond;
static int all_fibers_cs_init = 0;
static uint64_t sched_notify_epoch = 0;
static HANDLE reactor_iocp = NULL;
static INIT_ONCE win_iocp_once = INIT_ONCE_STATIC_INIT;

static BOOL CALLBACK init_win_iocp_cb(PINIT_ONCE once, PVOID param, PVOID* ctx) {
    (void)once;
    (void)param;
    (void)ctx;
    reactor_iocp = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
    return TRUE;
}

static inline void ensure_win_iocp(void) {
    InitOnceExecuteOnce(&win_iocp_once, init_win_iocp_cb, NULL, NULL);
}

static VOID CALLBACK win_iocp_wait_cb(PVOID lpParameter, BOOLEAN TimerOrWaitFired) {
    (void)TimerOrWaitFired;
    if (reactor_iocp) {
        PostQueuedCompletionStatus(reactor_iocp, 0, (ULONG_PTR)lpParameter, NULL);
    }
}

static void ensure_fibers_cs(void) {
    if (!all_fibers_cs_init) {
        InitializeCriticalSection(&all_fibers_cs);
        InitializeCriticalSection(&sched_cs);
        InitializeConditionVariable(&sched_cond);
        all_fibers_cs_init = 1;
    }
}

static inline void lock_all_fibers(void) {
    ensure_fibers_cs();
    EnterCriticalSection(&all_fibers_cs);
}

static inline void unlock_all_fibers(void) {
    LeaveCriticalSection(&all_fibers_cs);
}

static long long current_time_ms(void) {
    return (long long)GetTickCount64();
}

static void platform_wait_cond(volatile int* done_flag, long long timeout_ms) {
    ensure_fibers_cs();
    EnterCriticalSection(&sched_cs);
    if (!done_flag || !fiber_is_done(done_flag)) {
        if (timeout_ms < 0) {
            if (done_flag) {
                while (!fiber_is_done(done_flag)) {
                    SleepConditionVariableCS(&sched_cond, &sched_cs, INFINITE);
                }
            } else {
                SleepConditionVariableCS(&sched_cond, &sched_cs, INFINITE);
            }
        } else if (timeout_ms > 0) {
            SleepConditionVariableCS(&sched_cond, &sched_cs, (DWORD)timeout_ms);
        }
    }
    LeaveCriticalSection(&sched_cs);
}

static uint64_t platform_read_sched_epoch(void) {
    ensure_fibers_cs();
    EnterCriticalSection(&sched_cs);
    uint64_t ep = sched_notify_epoch;
    LeaveCriticalSection(&sched_cs);
    return ep;
}

static void platform_wait_cond_epoch(uint64_t expected_epoch, long long timeout_ms) {
    ensure_fibers_cs();
    EnterCriticalSection(&sched_cs);
    if (sched_notify_epoch == expected_epoch) {
        if (timeout_ms < 0) {
            while (sched_notify_epoch == expected_epoch) {
                SleepConditionVariableCS(&sched_cond, &sched_cs, INFINITE);
            }
        } else if (timeout_ms > 0) {
            SleepConditionVariableCS(&sched_cond, &sched_cs, (DWORD)timeout_ms);
        }
    }
    LeaveCriticalSection(&sched_cs);
}

static inline void platform_wake_scheduler_locked(void) {
    sched_notify_epoch++;
    WakeAllConditionVariable(&sched_cond);
    if (reactor_iocp) {
        PostQueuedCompletionStatus(reactor_iocp, 0, 0, NULL);
    }
}

static inline void platform_notify_done(volatile int* done_flag) {
    ensure_fibers_cs();
    EnterCriticalSection(&sched_cs);
    fiber_set_done(done_flag);
    platform_wake_scheduler_locked();
    LeaveCriticalSection(&sched_cs);
}

static inline void platform_sched_lock(void) {
    ensure_fibers_cs();
    EnterCriticalSection(&sched_cs);
}

static inline void platform_sched_unlock(void) {
    LeaveCriticalSection(&sched_cs);
}

#endif // _WIN32

typedef struct PaceFiber {
#ifndef _WIN32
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

static PACE_THREAD_LOCAL PaceFiber* current_fiber = NULL;
static PACE_THREAD_LOCAL int in_actor_worker = 0;
static PaceFiber* ready_queue_head = NULL;
static PaceFiber* ready_queue_tail = NULL;
static PaceFiber* pending_fiber_head = NULL;
static PaceFiber* pending_fiber_tail = NULL;
static SleepEntry* sleep_queue = NULL;
static FdWaitSlot* fd_wait_buckets[FD_WAIT_BUCKETS];
static size_t io_wait_count = 0;
static IoWaitEntry* io_deadline_head = NULL;

#ifndef _WIN32
static PaceContext main_loop_ctx;
#ifdef PACE_ASAN_FIBER
static void* main_asan_fake_stack = NULL;
#endif
#else
static LPVOID main_loop_fiber = NULL;

static void ensure_main_fiber(void) {
    if (!main_loop_fiber) {
        main_loop_fiber = ConvertThreadToFiber(NULL);
        if (!main_loop_fiber) {
            main_loop_fiber = GetCurrentFiber();
        }
    }
}
#endif

static void* pace_xmalloc(size_t size) {
    void* ptr = mi_malloc(size);
    if (!ptr) {
        fprintf(stderr, "Fatal error: out of memory in concurrency runtime\n");
        abort();
    }
    return ptr;
}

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

#ifndef _WIN32
#define FIBER_POOL_MAX 64
typedef struct PooledFiberCtx {
    PaceContext* ctx;
    void* stack;
    void* stack_base;
    size_t stack_alloc_size;
} PooledFiberCtx;

static PooledFiberCtx fiber_ctx_pool[FIBER_POOL_MAX];
static size_t fiber_ctx_pool_len = 0;

static void alloc_guarded_fiber_stack(void** out_stack, void** out_base, size_t* out_alloc_size) {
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
}

static void free_guarded_fiber_stack(void* base, size_t alloc_size) {
    if (base && alloc_size > 0) {
        munmap(base, alloc_size);
    }
}

static void acquire_fiber_ctx(PaceFiber* fiber) {
    if (fiber_ctx_pool_len > 0) {
        PooledFiberCtx pooled = fiber_ctx_pool[--fiber_ctx_pool_len];
        fiber->ctx = pooled.ctx;
        fiber->stack = pooled.stack;
        fiber->stack_base = pooled.stack_base;
        fiber->stack_alloc_size = pooled.stack_alloc_size;
    } else {
        fiber->ctx = (PaceContext*)pace_xmalloc(sizeof(PaceContext));
        alloc_guarded_fiber_stack(&fiber->stack, &fiber->stack_base, &fiber->stack_alloc_size);
    }
}

static void reclaim_fiber_ctx(PaceFiber* fiber) {
    if (!fiber->ctx && !fiber->stack && !fiber->stack_base) return;
    if (fiber->ctx && fiber->stack && fiber->stack_base && fiber_ctx_pool_len < FIBER_POOL_MAX) {
        fiber_ctx_pool[fiber_ctx_pool_len++] = (PooledFiberCtx){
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

static void drain_fiber_ctx_pool(void) {
    while (fiber_ctx_pool_len > 0) {
        PooledFiberCtx pooled = fiber_ctx_pool[--fiber_ctx_pool_len];
        free_guarded_fiber_stack(pooled.stack_base, pooled.stack_alloc_size);
        mi_free(pooled.ctx);
    }
}
#else
static void reclaim_fiber_ctx(PaceFiber* fiber) {
    if (fiber->win_fiber) {
        DeleteFiber(fiber->win_fiber);
        fiber->win_fiber = NULL;
    }
}

static void drain_fiber_ctx_pool(void) {}
#endif

static void platform_free_fiber_ctx(PaceFiber* fiber) {
#ifndef _WIN32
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

static void free_fd_wait_slots(void) {
    for (size_t i = 0; i < FD_WAIT_BUCKETS; i++) {
        FdWaitSlot* slot = fd_wait_buckets[i];
        fd_wait_buckets[i] = NULL;
        while (slot) {
            FdWaitSlot* next = slot->hash_next;
            mi_free(slot);
            slot = next;
        }
    }
    io_wait_count = 0;
    io_deadline_head = NULL;
}

static void cleanup_all_fibers(void) {
    drain_fiber_ctx_pool();
    free_fd_wait_slots();
}

static void enqueue_fiber(PaceFiber* fiber) {
    fiber->next = NULL;
    if (ready_queue_tail) {
        ready_queue_tail->next = fiber;
        ready_queue_tail = fiber;
    } else {
        ready_queue_head = ready_queue_tail = fiber;
    }
}

static PaceFiber* dequeue_fiber(void) {
    if (!ready_queue_head) return NULL;
    PaceFiber* f = ready_queue_head;
    ready_queue_head = f->next;
    if (!ready_queue_head) ready_queue_tail = NULL;
    return f;
}

static void enqueue_pending_fiber(PaceFiber* fiber) {
    fiber->next = NULL;
    platform_sched_lock();
    if (pending_fiber_tail) {
        pending_fiber_tail->next = fiber;
        pending_fiber_tail = fiber;
    } else {
        pending_fiber_tail = fiber;
#ifdef _MSC_VER
        pending_fiber_head = fiber;
#else
        __atomic_store_n(&pending_fiber_head, fiber, __ATOMIC_RELEASE);
#endif
    }
    platform_wake_scheduler_locked();
    platform_sched_unlock();
}

static int has_pending_fibers(void) {
#ifdef _MSC_VER
    platform_sched_lock();
    int has = pending_fiber_head != NULL;
    platform_sched_unlock();
    return has;
#else
    return __atomic_load_n(&pending_fiber_head, __ATOMIC_ACQUIRE) != NULL;
#endif
}

static void drain_pending_fibers(void);

static void insert_sleep_entry(PaceFiber* fiber, long long ms) {
    SleepEntry* entry = (SleepEntry*)pace_xmalloc(sizeof(SleepEntry));
    entry->fiber = fiber;
    entry->wakeup_time_ms = current_time_ms() + ms;

    if (!sleep_queue || sleep_queue->wakeup_time_ms >= entry->wakeup_time_ms) {
        entry->next = sleep_queue;
        sleep_queue = entry;
    } else {
        SleepEntry* curr = sleep_queue;
        while (curr->next && curr->next->wakeup_time_ms < entry->wakeup_time_ms) {
            curr = curr->next;
        }
        entry->next = curr->next;
        curr->next = entry;
    }
}

static void pace_check_sleep_queue(void) {
    long long now = current_time_ms();
    SleepEntry* prev = NULL;
    SleepEntry* curr = sleep_queue;
    while (curr) {
        if (now >= curr->wakeup_time_ms) {
            enqueue_fiber(curr->fiber);
            SleepEntry* to_free = curr;
            if (prev) {
                prev->next = curr->next;
                curr = curr->next;
            } else {
                sleep_queue = curr->next;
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

static FdWaitSlot* find_fd_slot(intptr_t fd) {
    FdWaitSlot* slot = fd_wait_buckets[fd_wait_bucket(fd)];
    while (slot) {
        if (slot->fd == fd) return slot;
        slot = slot->hash_next;
    }
    return NULL;
}

static FdWaitSlot* get_or_create_fd_slot(intptr_t fd) {
    size_t b = fd_wait_bucket(fd);
    FdWaitSlot* slot = fd_wait_buckets[b];
    while (slot) {
        if (slot->fd == fd) return slot;
        slot = slot->hash_next;
    }
    slot = (FdWaitSlot*)pace_xmalloc(sizeof(FdWaitSlot));
    slot->fd = fd;
    slot->readers = NULL;
    slot->writers = NULL;
    slot->epoll_registered = 0;
    slot->hash_next = fd_wait_buckets[b];
    fd_wait_buckets[b] = slot;
    return slot;
}

static void remove_deadline_entry(IoWaitEntry* target) {
    if (target->deadline_ms < 0) return;
    IoWaitEntry** pp = &io_deadline_head;
    while (*pp) {
        if (*pp == target) {
            *pp = target->deadline_next;
            target->deadline_next = NULL;
            return;
        }
        pp = &(*pp)->deadline_next;
    }
}

static void remove_slot_entry(FdWaitSlot* slot, IoWaitEntry* target) {
    IoWaitEntry** pp = target->for_write ? &slot->writers : &slot->readers;
    while (*pp) {
        if (*pp == target) {
            *pp = target->next;
            target->next = NULL;
            io_wait_count--;
            return;
        }
        pp = &(*pp)->next;
    }
}

static void wake_slot_waiters(FdWaitSlot* slot, int for_write, int result) {
    IoWaitEntry** head = for_write ? &slot->writers : &slot->readers;
    IoWaitEntry* list = *head;
    *head = NULL;
    while (list) {
        IoWaitEntry* e = list;
        list = e->next;
        e->next = NULL;
        remove_deadline_entry(e);
        io_wait_count--;
        e->result = result;
        enqueue_fiber(e->fiber);
    }
}

static long long next_io_deadline_wait(long long max_wait_ms) {
    if (!io_deadline_head) return max_wait_ms;
    long long now = current_time_ms();
    long long best = max_wait_ms;
    IoWaitEntry* cur = io_deadline_head;
    while (cur) {
        long long rem = cur->deadline_ms - now;
        if (rem < 0) rem = 0;
        if (best < 0 || rem < best) best = rem;
        cur = cur->deadline_next;
    }
    return best;
}

static void expire_io_deadlines(void) {
    if (!io_deadline_head) return;
    long long now = current_time_ms();
    IoWaitEntry** pp = &io_deadline_head;
    while (*pp) {
        IoWaitEntry* e = *pp;
        if (now >= e->deadline_ms) {
            *pp = e->deadline_next;
            e->deadline_next = NULL;
            FdWaitSlot* slot = find_fd_slot(e->fd);
            if (slot) {
                remove_slot_entry(slot, e);
            }
            e->result = 0;
            enqueue_fiber(e->fiber);
        } else {
            pp = &e->deadline_next;
        }
    }
}

#ifdef __linux__
static void ensure_epoll_registered(FdWaitSlot* slot) {
    if (slot->epoll_registered || reactor_epoll_fd < 0) return;
    struct epoll_event ev;
    ev.events = EPOLLIN | EPOLLOUT | EPOLLRDHUP | EPOLLET;
    ev.data.fd = (int)slot->fd;
    if (epoll_ctl(reactor_epoll_fd, EPOLL_CTL_ADD, (int)slot->fd, &ev) == 0) {
        slot->epoll_registered = 1;
    } else if (errno == EEXIST) {
        epoll_ctl(reactor_epoll_fd, EPOLL_CTL_MOD, (int)slot->fd, &ev);
        slot->epoll_registered = 1;
    }
}
#elif defined(__APPLE__)
static void arm_kqueue_fd(int fd) {
    if (reactor_kq_fd < 0) return;
    FdWaitSlot* slot = find_fd_slot((intptr_t)fd);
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
        kevent(reactor_kq_fd, ch, n, NULL, 0, NULL);
    }
}
#endif

static void poll_io_reactor(long long max_wait_ms) {
    long long wait_ms = next_io_deadline_wait(max_wait_ms);
#ifdef __linux__
    pthread_once(&reactor_once, init_reactor);
    if (reactor_epoll_fd >= 0) {
        struct epoll_event events[64];
        int n = epoll_wait(reactor_epoll_fd, events, 64, (int)wait_ms);
        for (int i = 0; i < n; i++) {
            if (events[i].data.fd == -1) {
                uint64_t val;
                while (read(reactor_wake_fd, &val, sizeof(val)) > 0) {}
                continue;
            }
            int rfd = events[i].data.fd;
            uint32_t rev = events[i].events;
            int has_err = (rev & EPOLLERR) != 0;
            int is_hup = (rev & (EPOLLHUP | EPOLLRDHUP)) != 0;
            FdWaitSlot* slot = find_fd_slot((intptr_t)rfd);
            if (!slot) continue;
            int res = has_err ? -1 : 1;
            if ((has_err || is_hup || (rev & EPOLLIN)) && slot->readers) {
                wake_slot_waiters(slot, 0, res);
            }
            if ((has_err || is_hup || (rev & EPOLLOUT)) && slot->writers) {
                wake_slot_waiters(slot, 1, res);
            }
        }
        expire_io_deadlines();
        return;
    }
#elif defined(__APPLE__)
    pthread_once(&reactor_once, init_reactor);
    if (reactor_kq_fd >= 0) {
        struct timespec ts;
        struct timespec* tsp = NULL;
        if (wait_ms >= 0) {
            ts.tv_sec = wait_ms / 1000;
            ts.tv_nsec = (wait_ms % 1000) * 1000000L;
            tsp = &ts;
        }
        struct kevent events[64];
        int n = kevent(reactor_kq_fd, NULL, 0, events, 64, tsp);
        for (int i = 0; i < n; i++) {
            if (events[i].filter == EVFILT_USER) {
                continue;
            }
            int rfd = (int)events[i].ident;
            int has_err = (events[i].flags & EV_ERROR) != 0;
            int is_eof = (events[i].flags & EV_EOF) != 0;
            FdWaitSlot* slot = find_fd_slot((intptr_t)rfd);
            if (!slot) continue;
            int res = has_err ? -1 : 1;
            if ((has_err || is_eof || events[i].filter == EVFILT_READ) && slot->readers) {
                wake_slot_waiters(slot, 0, res);
            }
            if ((has_err || is_eof || events[i].filter == EVFILT_WRITE) && slot->writers) {
                wake_slot_waiters(slot, 1, res);
            }
            arm_kqueue_fd(rfd);
        }
        expire_io_deadlines();
        return;
    }
#elif !defined(_WIN32)
    if (io_wait_count > 0) {
        size_t count = io_wait_count;
        struct pollfd stack_pfds[64];
        struct pollfd* pfds = count <= 64
            ? stack_pfds
            : (struct pollfd*)malloc(count * sizeof(struct pollfd));
        if (pfds) {
            size_t idx = 0;
            for (size_t b = 0; b < FD_WAIT_BUCKETS && idx < count; b++) {
                for (FdWaitSlot* slot = fd_wait_buckets[b]; slot && idx < count; slot = slot->hash_next) {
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
                    FdWaitSlot* slot = find_fd_slot((intptr_t)pfds[i].fd);
                    if (!slot) continue;
                    int has_err = (rev & (POLLERR | POLLNVAL)) != 0;
                    int is_hup = (rev & POLLHUP) != 0;
                    int res = has_err ? -1 : 1;
                    if ((has_err || is_hup || (rev & POLLIN)) && slot->readers) {
                        wake_slot_waiters(slot, 0, res);
                    }
                    if ((has_err || is_hup || (rev & POLLOUT)) && slot->writers) {
                        wake_slot_waiters(slot, 1, res);
                    }
                }
            }
            if (pfds != stack_pfds) {
                free(pfds);
            }
            expire_io_deadlines();
            return;
        }
    }
#else
    ensure_win_iocp();
    if (reactor_iocp && io_wait_count > 0) {
        DWORD iocp_wait = (wait_ms < 0) ? INFINITE : (DWORD)wait_ms;
        DWORD bytes = 0;
        ULONG_PTR key = 0;
        LPOVERLAPPED ov = NULL;
        if (GetQueuedCompletionStatus(reactor_iocp, &bytes, &key, &ov, iocp_wait) && key != 0) {
            SOCKET ready_sock = (SOCKET)key;
            FdWaitSlot* slot = find_fd_slot((intptr_t)ready_sock);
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
                        wake_slot_waiters(slot, 0, res);
                    }
                    if ((has_err || is_hup || (rev & POLLOUT)) && slot->writers) {
                        wake_slot_waiters(slot, 1, res);
                    }
                }
            }
        }
        expire_io_deadlines();
        return;
    }
#endif
    if (wait_ms > 0) {
        pace_time_sleep_ms(wait_ms);
    }
    expire_io_deadlines();
}

static inline int platform_can_run_fiber(PaceFiber* f) {
#ifndef _WIN32
    return f && f->ctx;
#else
    return f && f->win_fiber;
#endif
}

static inline void platform_switch_to_fiber(PaceFiber* f) {
#ifndef _WIN32
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(&main_asan_fake_stack, f->stack, FIBER_STACK_SIZE);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(&main_loop_ctx, f->ctx);
#else
    swapcontext(&main_loop_ctx, f->ctx);
#endif
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(main_asan_fake_stack, NULL, NULL);
#endif
#else
    SwitchToFiber(f->win_fiber);
#endif
}

static inline int platform_can_yield_current(void) {
#ifndef _WIN32
    return current_fiber && current_fiber->ctx;
#else
    return current_fiber != NULL;
#endif
}

static inline void platform_yield_to_main(void) {
#ifndef _WIN32
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(&current_fiber->asan_fake_stack, NULL, 0);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(current_fiber->ctx, &main_loop_ctx);
#else
    swapcontext(current_fiber->ctx, &main_loop_ctx);
#endif
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(current_fiber->asan_fake_stack, NULL, NULL);
#endif
#else
    SwitchToFiber(main_loop_fiber);
#endif
}

void pace_event_loop_init(void) {
    ready_queue_head = NULL;
    ready_queue_tail = NULL;
    sleep_queue = NULL;
    current_fiber = NULL;
#ifdef _WIN32
    ensure_fibers_cs();
    ensure_main_fiber();
#endif
}

static int fiber_wait_still_blocked(PaceFiber* f, long long* wait_ms_io) {
    PaceFiber* w = f->waiting_on;
    if (!w || w == (void*)1 || w == (void*)2) return 0;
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
#ifdef _WIN32
    ensure_main_fiber();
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
            while (!fiber_is_done(&target->is_done)) {
                platform_wait_cond(&target->is_done, -1);
            }
            fiber_set_awaited(&target->awaited);
            if (target->result_is_arc && target->result) {
                pace_retain_fast(target->result);
            }
            return target->result;
        }
        if (platform_can_yield_current()) {
            current_fiber->waiting_on = target;
            platform_yield_to_main();
        } else {
            PaceFiber* first_blocked = NULL;
            uint64_t blocked_epoch = 0;
            while (!fiber_is_done(&target->is_done)) {
                drain_pending_fibers();
                pace_check_sleep_queue();
                PaceFiber* next_f = dequeue_fiber();
                if (platform_can_run_fiber(next_f)) {
                    if (fiber_wait_still_blocked(next_f, NULL)) {
                        enqueue_fiber(next_f);
                        if (!first_blocked) {
                            first_blocked = next_f;
                            blocked_epoch = platform_read_sched_epoch();
                        } else if (first_blocked == next_f) {
                            long long wait_ms = -1;
                            if (sleep_queue) {
                                wait_ms = sleep_queue->wakeup_time_ms - current_time_ms();
                                if (wait_ms < 0) wait_ms = 0;
                            }
                            fiber_wait_still_blocked(next_f, &wait_ms);
                            if (io_wait_count > 0) {
                                poll_io_reactor(wait_ms);
                            } else {
                                platform_wait_cond_epoch(blocked_epoch, wait_ms);
                            }
                            first_blocked = NULL;
                        }
                        continue;
                    } else {
                        next_f->waiting_on = NULL;
                        first_blocked = NULL;
                    }
                    current_fiber = next_f;
                    platform_switch_to_fiber(next_f);
                    current_fiber = NULL;
                    if (fiber_is_done(&next_f->is_done)) {
                        reclaim_fiber_ctx(next_f);
                        pace_release_fast(next_f);
                    } else if (next_f->waiting_on != (void*)1 && next_f->waiting_on != (void*)2) {
                        enqueue_fiber(next_f);
                    }
                } else if (io_wait_count > 0) {
                    long long wait_ms = -1;
                    if (sleep_queue) {
                        wait_ms = sleep_queue->wakeup_time_ms - current_time_ms();
                        if (wait_ms < 0) wait_ms = 0;
                    }
                    poll_io_reactor(wait_ms);
                } else if (sleep_queue) {
                    long long now = current_time_ms();
                    long long sleep_time = sleep_queue->wakeup_time_ms - now;
                    if (sleep_time > 0) {
                        uint64_t ep = platform_read_sched_epoch();
                        drain_pending_fibers();
                        if (!ready_queue_head && io_wait_count == 0 && !fiber_is_done(&target->is_done)) {
                            platform_wait_cond_epoch(ep, sleep_time);
                        }
                    }
                } else {
                    uint64_t ep = platform_read_sched_epoch();
                    drain_pending_fibers();
                    if (!ready_queue_head && !sleep_queue && io_wait_count == 0 && !fiber_is_done(&target->is_done)) {
                        platform_wait_cond_epoch(ep, -1);
                    }
                }
            }
        }
    }

    void* result = target->result;
    fiber_set_awaited(&target->awaited);
    reclaim_fiber_ctx(target);
    if (target->result_is_arc && result) {
        pace_retain_fast(result);
    }
    return result;
}

void pace_event_loop_run(void) {
#ifdef _WIN32
    ensure_main_fiber();
#endif
    PaceFiber* first_blocked = NULL;
    uint64_t blocked_epoch = 0;
    drain_pending_fibers();
    while (ready_queue_head || sleep_queue || io_wait_count > 0 || has_pending_fibers()) {
        drain_pending_fibers();
        pace_check_sleep_queue();

        PaceFiber* f = dequeue_fiber();
        if (f) {
            if (fiber_wait_still_blocked(f, NULL)) {
                enqueue_fiber(f);
                if (!first_blocked) {
                    first_blocked = f;
                    blocked_epoch = platform_read_sched_epoch();
                } else if (first_blocked == f) {
                    long long wait_ms = -1;
                    if (sleep_queue) {
                        wait_ms = sleep_queue->wakeup_time_ms - current_time_ms();
                        if (wait_ms < 0) wait_ms = 0;
                    }
                    fiber_wait_still_blocked(f, &wait_ms);
                    if (io_wait_count > 0) {
                        poll_io_reactor(wait_ms);
                    } else {
                        platform_wait_cond_epoch(blocked_epoch, wait_ms);
                    }
                    first_blocked = NULL;
                }
                continue;
            } else {
                f->waiting_on = NULL;
                first_blocked = NULL;
            }

            current_fiber = f;
            platform_switch_to_fiber(f);
            current_fiber = NULL;

            if (fiber_is_done(&f->is_done)) {
                reclaim_fiber_ctx(f);
                pace_release_fast(f);
            } else if (f->waiting_on != (void*)1 && f->waiting_on != (void*)2) {
                enqueue_fiber(f);
            }
        } else if (io_wait_count > 0) {
            long long wait_ms = -1;
            if (sleep_queue) {
                wait_ms = sleep_queue->wakeup_time_ms - current_time_ms();
                if (wait_ms < 0) wait_ms = 0;
            }
            poll_io_reactor(wait_ms);
        } else if (sleep_queue) {
            long long now = current_time_ms();
            long long sleep_time = sleep_queue->wakeup_time_ms - now;
            if (sleep_time > 0) {
                platform_wait_cond(NULL, sleep_time);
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

#ifndef _WIN32

// Trampoline to run fiber func
static void fiber_trampoline(void) {
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(NULL, NULL, NULL);
#endif
    PaceFiber* fiber = current_fiber;
    fiber->func(fiber->arg);
    platform_notify_done(&fiber->is_done);
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(NULL, NULL, 0);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(fiber->ctx, &main_loop_ctx);
#else
    setcontext(&main_loop_ctx);
#endif
}

static void fiber_sleep_trampoline(void) {
#ifdef PACE_ASAN_FIBER
    __sanitizer_finish_switch_fiber(NULL, NULL, NULL);
#endif
    long long ms = current_fiber->sleep_ms;
    insert_sleep_entry(current_fiber, ms);

    // Prevent event loop from immediately re-enqueueing this fiber
    current_fiber->waiting_on = (void*)1;
    platform_yield_to_main();

    // Woken up
    current_fiber->waiting_on = NULL;
    platform_notify_done(&current_fiber->is_done);
#ifdef PACE_ASAN_FIBER
    __sanitizer_start_switch_fiber(NULL, NULL, 0);
#endif
#ifdef PACE_USE_ASM_CTX
    pace_ctx_swap(current_fiber->ctx, &main_loop_ctx);
#else
    setcontext(&main_loop_ctx);
#endif
}

static void init_fiber_platform_ctx(PaceFiber* fiber) {
    acquire_fiber_ctx(fiber);
#ifdef PACE_USE_ASM_CTX
    pace_ctx_make(
        fiber->ctx,
        (char*)fiber->stack + FIBER_STACK_SIZE,
        fiber->is_sleep ? fiber_sleep_trampoline : fiber_trampoline
    );
#else
    getcontext(fiber->ctx);
    fiber->ctx->uc_stack.ss_sp = fiber->stack;
    fiber->ctx->uc_stack.ss_size = FIBER_STACK_SIZE;
    fiber->ctx->uc_link = &main_loop_ctx;
    makecontext(
        fiber->ctx,
        (void (*)())(fiber->is_sleep ? fiber_sleep_trampoline : fiber_trampoline),
        0
    );
#endif
}

#else // _WIN32

static VOID CALLBACK win_fiber_trampoline(PVOID lpParameter) {
    PaceFiber* fiber = (PaceFiber*)lpParameter;
    if (fiber->is_sleep) {
        insert_sleep_entry(fiber, fiber->sleep_ms);
        fiber->waiting_on = (void*)1;
        SwitchToFiber(main_loop_fiber);
        fiber->waiting_on = NULL;
    } else if (fiber->func) {
        fiber->func(fiber->arg);
    }
    platform_notify_done(&fiber->is_done);
    SwitchToFiber(main_loop_fiber);
}

static void init_fiber_platform_ctx(PaceFiber* fiber) {
    ensure_main_fiber();
    fiber->win_fiber = CreateFiber(FIBER_STACK_SIZE, win_fiber_trampoline, fiber);
    if (!fiber->win_fiber) {
        fprintf(stderr, "Fatal error: CreateFiber failed in init_fiber_platform_ctx\n");
        abort();
    }
}

#endif // _WIN32

static void drain_pending_fibers(void) {
    if (!has_pending_fibers()) return;
    platform_sched_lock();
    PaceFiber* list = pending_fiber_head;
#ifdef _MSC_VER
    pending_fiber_head = NULL;
#else
    __atomic_store_n(&pending_fiber_head, NULL, __ATOMIC_RELEASE);
#endif
    pending_fiber_tail = NULL;
    platform_sched_unlock();
    while (list) {
        PaceFiber* fiber = list;
        list = fiber->next;
        fiber->next = NULL;
        init_fiber_platform_ctx(fiber);
        enqueue_fiber(fiber);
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
#ifndef _WIN32
        fiber->ctx = NULL;
        fiber->stack = NULL;
        fiber->stack_base = NULL;
        fiber->stack_alloc_size = 0;
#else
        fiber->win_fiber = NULL;
#endif
        enqueue_pending_fiber(fiber);
        return fiber;
    }

    init_fiber_platform_ctx(fiber);
    enqueue_fiber(fiber);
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
                        platform_notify_done(&((PaceFiber*)msg->future)->is_done);
                        pace_release_fast(msg->future);
                    }
                    current_fiber = NULL;
                    mi_free(msg);
                }
            }
            pace_release_fast(actor);
        }
    }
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
#ifndef _WIN32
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
#ifdef _WIN32
    ensure_main_fiber();
#endif
    if (current_fiber && platform_can_yield_current()) {
        insert_sleep_entry(current_fiber, ms > 0 ? ms : 1);
        current_fiber->waiting_on = (void*)1;
        platform_yield_to_main();
        current_fiber->waiting_on = NULL;
    } else {
        pace_time_sleep_ms(ms > 0 ? ms : 1);
    }
}

void pace_reactor_forget_fd(intptr_t fd) {
    FdWaitSlot* slot = find_fd_slot(fd);
    if (!slot) return;
#ifdef __linux__
    if (slot->epoll_registered && reactor_epoll_fd >= 0) {
        epoll_ctl(reactor_epoll_fd, EPOLL_CTL_DEL, (int)fd, NULL);
    }
#endif
    slot->epoll_registered = 0;
    wake_slot_waiters(slot, 0, -1);
    wake_slot_waiters(slot, 1, -1);
}

int pace_fiber_wait_io(intptr_t fd, int for_write, int64_t timeout_ms) {
#ifdef _WIN32
    ensure_main_fiber();
#endif
    if (current_fiber && platform_can_yield_current()) {
#if defined(__linux__) || defined(__APPLE__)
        pthread_once(&reactor_once, init_reactor);
#endif
        IoWaitEntry entry;
        entry.fiber = current_fiber;
        entry.fd = fd;
        entry.for_write = for_write;
        entry.deadline_ms = (timeout_ms >= 0) ? (current_time_ms() + timeout_ms) : -1;
        entry.result = 0;
        entry.next = NULL;
        entry.deadline_next = NULL;
        FdWaitSlot* slot = get_or_create_fd_slot(fd);
        if (for_write) {
            entry.next = slot->writers;
            slot->writers = &entry;
        } else {
            entry.next = slot->readers;
            slot->readers = &entry;
        }
        io_wait_count++;
        if (entry.deadline_ms >= 0) {
            entry.deadline_next = io_deadline_head;
            io_deadline_head = &entry;
        }
#ifdef __linux__
        if (reactor_epoll_fd >= 0) {
            ensure_epoll_registered(slot);
        }
#elif defined(__APPLE__)
        if (reactor_kq_fd >= 0) {
            arm_kqueue_fd((int)fd);
        }
#elif defined(_WIN32)
        ensure_win_iocp();
        entry.wsa_event = WSACreateEvent();
        entry.wait_handle = NULL;
        if (entry.wsa_event != WSA_INVALID_EVENT) {
            long ev_mask = for_write ? (FD_WRITE | FD_CONNECT | FD_CLOSE) : (FD_READ | FD_ACCEPT | FD_CLOSE);
            WSAEventSelect((SOCKET)fd, entry.wsa_event, ev_mask);
            RegisterWaitForSingleObject(
                &entry.wait_handle,
                entry.wsa_event,
                win_iocp_wait_cb,
                (PVOID)fd,
                INFINITE,
                WT_EXECUTEONLYONCE
            );
        }
#endif
        current_fiber->waiting_on = (void*)2;
        platform_yield_to_main();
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
    platform_notify_done(&req->token.is_done);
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
#if defined(__linux__) || defined(__APPLE__)
    pthread_once(&reactor_once, init_reactor);
#endif
    PaceBlockingReq* req = (PaceBlockingReq*)pace_xmalloc(sizeof(PaceBlockingReq));
    memset(req, 0, sizeof(PaceBlockingReq));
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
        mi_free(req);
        fn(ctx);
        return 1;
    }
#endif
    current_fiber->waiting_on = &req->token;
    platform_yield_to_main();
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

#if defined(__APPLE__) && !defined(PACE_USE_ASM_CTX)
#pragma GCC diagnostic pop
#endif
