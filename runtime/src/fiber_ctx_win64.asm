; Microsoft x64 fast fiber context swap for pace-rt (MASM / ml64.exe)
;
; extern void pace_ctx_swap(PaceContext* from /* rcx */, PaceContext* to /* rdx */);
;
; PaceContext layout (16-byte aligned, size 0x110):
;   0x00: rbx
;   0x08: rbp
;   0x10: rdi
;   0x18: rsi
;   0x20: r12
;   0x28: r13
;   0x30: r14
;   0x38: r15
;   0x40: rsp
;   0x48: rip
;   0x50: nt_tib_stack_base    (gs:[0x08])
;   0x58: nt_tib_stack_limit   (gs:[0x10])
;   0x60: nt_tib_dealloc_stack (gs:[0x1478])
;   0x68: _pad
;   0x70..0x10f: xmm6..xmm15 (10 x 16 bytes)

.code

pace_ctx_swap PROC
    ; Save non-volatile general-purpose registers
    mov [rcx + 000h], rbx
    mov [rcx + 008h], rbp
    mov [rcx + 010h], rdi
    mov [rcx + 018h], rsi
    mov [rcx + 020h], r12
    mov [rcx + 028h], r13
    mov [rcx + 030h], r14
    mov [rcx + 038h], r15

    ; Save caller stack pointer and return address
    lea rax, [rsp + 8]
    mov [rcx + 040h], rax
    mov rax, [rsp]
    mov [rcx + 048h], rax

    ; Save NT_TIB stack bounds from TEB (gs)
    mov rax, qword ptr gs:[0008h]
    mov [rcx + 050h], rax
    mov rax, qword ptr gs:[0010h]
    mov [rcx + 058h], rax
    mov rax, qword ptr gs:[1478h]
    mov [rcx + 060h], rax

    ; Save non-volatile XMM registers (xmm6..xmm15)
    movdqu [rcx + 070h], xmm6
    movdqu [rcx + 080h], xmm7
    movdqu [rcx + 090h], xmm8
    movdqu [rcx + 0a0h], xmm9
    movdqu [rcx + 0b0h], xmm10
    movdqu [rcx + 0c0h], xmm11
    movdqu [rcx + 0d0h], xmm12
    movdqu [rcx + 0e0h], xmm13
    movdqu [rcx + 0f0h], xmm14
    movdqu [rcx + 100h], xmm15

    ; Restore non-volatile XMM registers (xmm6..xmm15)
    movdqu xmm6,  [rdx + 070h]
    movdqu xmm7,  [rdx + 080h]
    movdqu xmm8,  [rdx + 090h]
    movdqu xmm9,  [rdx + 0a0h]
    movdqu xmm10, [rdx + 0b0h]
    movdqu xmm11, [rdx + 0c0h]
    movdqu xmm12, [rdx + 0d0h]
    movdqu xmm13, [rdx + 0e0h]
    movdqu xmm14, [rdx + 0f0h]
    movdqu xmm15, [rdx + 100h]

    ; Restore NT_TIB stack bounds to TEB (gs)
    mov rax, [rdx + 050h]
    mov qword ptr gs:[0008h], rax
    mov rax, [rdx + 058h]
    mov qword ptr gs:[0010h], rax
    mov rax, [rdx + 060h]
    mov qword ptr gs:[1478h], rax

    ; Restore non-volatile general-purpose registers
    mov rbx, [rdx + 000h]
    mov rbp, [rdx + 008h]
    mov rdi, [rdx + 010h]
    mov rsi, [rdx + 018h]
    mov r12, [rdx + 020h]
    mov r13, [rdx + 028h]
    mov r14, [rdx + 030h]
    mov r15, [rdx + 038h]

    ; Switch stack and jump to target instruction pointer
    mov rsp, [rdx + 040h]
    jmp qword ptr [rdx + 048h]
pace_ctx_swap ENDP

END
