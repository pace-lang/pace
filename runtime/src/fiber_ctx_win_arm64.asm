; Windows ARM64 fast fiber context swap for pace-rt (ARMASM64 / armasm64.exe)
;
; extern void pace_ctx_swap(PaceContext* from /* x0 */, PaceContext* to /* x1 */);
;
; PaceContext layout (16-byte aligned, size 0xC0):
;   0x00: x19, x20
;   0x10: x21, x22
;   0x20: x23, x24
;   0x30: x25, x26
;   0x40: x27, x28
;   0x50: x29, x30
;   0x60: sp
;   0x68: nt_tib_stack_base    ([x18, #0x08])
;   0x70: nt_tib_stack_limit   ([x18, #0x10])
;   0x78: nt_tib_dealloc_stack ([x18, #0x1478])
;   0x80: d8, d9
;   0x90: d10, d11
;   0xA0: d12, d13
;   0xB0: d14, d15

    AREA    |.text|, CODE, READONLY, ALIGN=2
    EXPORT  pace_ctx_swap

pace_ctx_swap PROC
    ; Save callee-saved GPRs
    stp     x19, x20, [x0, #0x00]
    stp     x21, x22, [x0, #0x10]
    stp     x23, x24, [x0, #0x20]
    stp     x25, x26, [x0, #0x30]
    stp     x27, x28, [x0, #0x40]
    stp     x29, x30, [x0, #0x50]
    mov     x2, sp
    str     x2, [x0, #0x60]

    ; Save NT_TIB stack bounds from TEB (x18)
    ldr     x2, [x18, #0x08]
    str     x2, [x0, #0x68]
    ldr     x2, [x18, #0x10]
    str     x2, [x0, #0x70]
    ldr     x2, [x18, #0x1478]
    str     x2, [x0, #0x78]

    ; Save callee-saved FP/SIMD registers (d8..d15)
    stp     d8, d9, [x0, #0x80]
    stp     d10, d11, [x0, #0x90]
    stp     d12, d13, [x0, #0xA0]
    stp     d14, d15, [x0, #0xB0]

    ; Restore callee-saved FP/SIMD registers (d8..d15)
    ldp     d8, d9, [x1, #0x80]
    ldp     d10, d11, [x1, #0x90]
    ldp     d12, d13, [x1, #0xA0]
    ldp     d14, d15, [x1, #0xB0]

    ; Restore NT_TIB stack bounds to TEB (x18)
    ldr     x2, [x1, #0x68]
    str     x2, [x18, #0x08]
    ldr     x2, [x1, #0x70]
    str     x2, [x18, #0x10]
    ldr     x2, [x1, #0x78]
    str     x2, [x18, #0x1478]

    ; Restore callee-saved GPRs and stack pointer
    ldp     x19, x20, [x1, #0x00]
    ldp     x21, x22, [x1, #0x10]
    ldp     x23, x24, [x1, #0x20]
    ldp     x25, x26, [x1, #0x30]
    ldp     x27, x28, [x1, #0x40]
    ldp     x29, x30, [x1, #0x50]
    ldr     x2, [x1, #0x60]
    mov     sp, x2
    ret
    ENDP

    END
