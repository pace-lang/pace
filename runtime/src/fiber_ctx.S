#if defined(__APPLE__)
#define PACE_SYM(name) _##name
#else
#define PACE_SYM(name) name
#endif

#if (defined(__x86_64__) || defined(_M_X64)) && defined(_WIN32)

.text
.globl PACE_SYM(pace_ctx_swap)
.p2align 4
PACE_SYM(pace_ctx_swap):
    movq %rbx, 0x00(%rcx)
    movq %rbp, 0x08(%rcx)
    movq %rdi, 0x10(%rcx)
    movq %rsi, 0x18(%rcx)
    movq %r12, 0x20(%rcx)
    movq %r13, 0x28(%rcx)
    movq %r14, 0x30(%rcx)
    movq %r15, 0x38(%rcx)
    leaq 8(%rsp), %rax
    movq %rax, 0x40(%rcx)
    movq (%rsp), %rax
    movq %rax, 0x48(%rcx)

    movq %gs:0x08, %rax
    movq %rax, 0x50(%rcx)
    movq %gs:0x10, %rax
    movq %rax, 0x58(%rcx)
    movq %gs:0x1478, %rax
    movq %rax, 0x60(%rcx)

    movdqu %xmm6, 0x70(%rcx)
    movdqu %xmm7, 0x80(%rcx)
    movdqu %xmm8, 0x90(%rcx)
    movdqu %xmm9, 0xa0(%rcx)
    movdqu %xmm10, 0xb0(%rcx)
    movdqu %xmm11, 0xc0(%rcx)
    movdqu %xmm12, 0xd0(%rcx)
    movdqu %xmm13, 0xe0(%rcx)
    movdqu %xmm14, 0xf0(%rcx)
    movdqu %xmm15, 0x100(%rcx)

    movdqu 0x70(%rdx), %xmm6
    movdqu 0x80(%rdx), %xmm7
    movdqu 0x90(%rdx), %xmm8
    movdqu 0xa0(%rdx), %xmm9
    movdqu 0xb0(%rdx), %xmm10
    movdqu 0xc0(%rdx), %xmm11
    movdqu 0xd0(%rdx), %xmm12
    movdqu 0xe0(%rdx), %xmm13
    movdqu 0xf0(%rdx), %xmm14
    movdqu 0x100(%rdx), %xmm15

    movq 0x50(%rdx), %rax
    movq %rax, %gs:0x08
    movq 0x58(%rdx), %rax
    movq %rax, %gs:0x10
    movq 0x60(%rdx), %rax
    movq %rax, %gs:0x1478

    movq 0x00(%rdx), %rbx
    movq 0x08(%rdx), %rbp
    movq 0x10(%rdx), %rdi
    movq 0x18(%rdx), %rsi
    movq 0x20(%rdx), %r12
    movq 0x28(%rdx), %r13
    movq 0x30(%rdx), %r14
    movq 0x38(%rdx), %r15
    movq 0x40(%rdx), %rsp
    jmpq *0x48(%rdx)

#elif defined(__x86_64__) || defined(_M_X64)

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

#elif (defined(__aarch64__) || defined(_M_ARM64)) && defined(_WIN32)

.text
.globl PACE_SYM(pace_ctx_swap)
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

    ldr x2, [x18, #0x08]
    str x2, [x0, #0x68]
    ldr x2, [x18, #0x10]
    str x2, [x0, #0x70]
    ldr x2, [x18, #0x1478]
    str x2, [x0, #0x78]

    stp d8, d9, [x0, #0x80]
    stp d10, d11, [x0, #0x90]
    stp d12, d13, [x0, #0xa0]
    stp d14, d15, [x0, #0xb0]

    ldp d8, d9, [x1, #0x80]
    ldp d10, d11, [x1, #0x90]
    ldp d12, d13, [x1, #0xa0]
    ldp d14, d15, [x1, #0xb0]

    ldr x2, [x1, #0x68]
    str x2, [x18, #0x08]
    ldr x2, [x1, #0x70]
    str x2, [x18, #0x10]
    ldr x2, [x1, #0x78]
    str x2, [x18, #0x1478]

    ldp x19, x20, [x1, #0x00]
    ldp x21, x22, [x1, #0x10]
    ldp x23, x24, [x1, #0x20]
    ldp x25, x26, [x1, #0x30]
    ldp x27, x28, [x1, #0x40]
    ldp x29, x30, [x1, #0x50]
    ldr x2, [x1, #0x60]
    mov sp, x2
    ret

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
