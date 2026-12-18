#if defined(__APPLE__)
#define PACE_SYM(name) _##name
#else
#define PACE_SYM(name) name
#endif

#if defined(__x86_64__) || defined(_M_X64)

.text
.globl PACE_SYM(pace_ctx_swap)
#if !defined(__APPLE__)
.type pace_ctx_swap, @function
#endif
.p2align 4
PACE_SYM(pace_ctx_swap):
    movq %rbx, 0x00(%rdi)
    movq %rbp, 0x08(%rdi)
    movq %r12, 0x10(%rdi)
    movq %r13, 0x18(%rdi)
    movq %r14, 0x20(%rdi)
    movq %r15, 0x28(%rdi)
    leaq 8(%rsp), %rax
    movq %rax, 0x30(%rdi)
    movq (%rsp), %rax
    movq %rax, 0x38(%rdi)

    movq 0x00(%rsi), %rbx
    movq 0x08(%rsi), %rbp
    movq 0x10(%rsi), %r12
    movq 0x18(%rsi), %r13
    movq 0x20(%rsi), %r14
    movq 0x28(%rsi), %r15
    movq 0x30(%rsi), %rsp
    jmpq *0x38(%rsi)
#if !defined(__APPLE__)
.size pace_ctx_swap, .-pace_ctx_swap
#endif

#elif defined(__aarch64__)

.text
.globl PACE_SYM(pace_ctx_swap)
#if !defined(__APPLE__)
.type pace_ctx_swap, %function
#endif
.p2align 2
PACE_SYM(pace_ctx_swap):
    stp x19, x20, [x0, #0x00]
    stp x21, x22, [x0, #0x10]
    stp x23, x24, [x0, #0x20]
    stp x25, x26, [x0, #0x30]
    stp x27, x28, [x0, #0x40]
    stp x29, x30, [x0, #0x50]
    mov x2, sp
    str x2, [x0, #0x60]
    stp d8, d9, [x0, #0x70]
    stp d10, d11, [x0, #0x80]
    stp d12, d13, [x0, #0x90]
    stp d14, d15, [x0, #0xa0]

    ldp x19, x20, [x1, #0x00]
    ldp x21, x22, [x1, #0x10]
    ldp x23, x24, [x1, #0x20]
    ldp x25, x26, [x1, #0x30]
    ldp x27, x28, [x1, #0x40]
    ldp x29, x30, [x1, #0x50]
    ldr x2, [x1, #0x60]
    mov sp, x2
    ldp d8, d9, [x1, #0x70]
    ldp d10, d11, [x1, #0x80]
    ldp d12, d13, [x1, #0x90]
    ldp d14, d15, [x1, #0xa0]
    ret
#if !defined(__APPLE__)
.size pace_ctx_swap, .-pace_ctx_swap
#endif

#endif

#if defined(__linux__) && defined(__ELF__)
.section .note.GNU-stack,"",@progbits
#endif
