// Linux AArch64 page-mapping runtime helpers. These are leaf functions using
// only AAPCS64 caller-saved registers; syscall numbers and registers follow
// the Linux AArch64 ABI (x8 + SVC #0). The emitted ELF embeds the .text bytes.
.text
.p2align 2
.global __rt_page_map
.type __rt_page_map,%function
__rt_page_map: // x0=bytes, x1=status ptr, x2=status len -> x0=owner
    cmp     x2, #1
    b.lt    .Lmap_bad_status
    mov     x11, x1
    cmp     x0, #1
    b.lt    .Lmap_invalid
    // Linux page size is supplied as AT_PAGESZ in the original process auxv.
    // x19 is initialized by _start and preserved by Golda functions/helpers.
    mov     x17, x19
    ldr     x9, [x17]
    add     x17, x17, #8
    add     x17, x17, x9, lsl #3
    add     x17, x17, #8
.Lmap_env:
    ldr     x9, [x17], #8
    cbnz    x9, .Lmap_env
.Lmap_auxv:
    ldp     x9, x10, [x17], #16
    cmp     x9, #6
    b.eq    .Lmap_pagesize
    cbnz    x9, .Lmap_auxv
    b       .Lmap_invalid
.Lmap_pagesize:
    cmp     x10, #4096
    b.lo    .Lmap_invalid
    subs    x9, x10, #1
    tst     x10, x9
    b.ne    .Lmap_invalid
    mov     x13, x10
    mov     x10, x0
    sub     x16, x13, #1
    adds    x9, x10, x16
    b.cs    .Lmap_overflow
    tbnz    x9, #63, .Lmap_overflow
    bic     x9, x9, x16
    adds    x9, x9, x13
    b.cs    .Lmap_overflow
    tbnz    x9, #63, .Lmap_overflow
    mov     x12, x9
    mov     x0, #0
    mov     x1, x12
    mov     x2, #3
    mov     x3, #0x22
    mov     x4, #-1
    mov     x5, #0
    mov     x8, #222
    svc     #0
    tbnz    x0, #63, .Lmap_sys_error
    mov     x15, x0
    str     x10, [x15]
    str     x12, [x15, #8]
    mov     x14, #3
    str     x14, [x15, #16]
    movz    x14, #0x4150
    movk    x14, #0x504d, lsl #16
    str     x14, [x15, #24]
    str     x13, [x15, #32]
    str     xzr, [x11]
    mov     x0, x15
    ret
.Lmap_sys_error:
    str     x0, [x11]
    mov     x0, #0
    ret
.Lmap_invalid:
    mov     x0, #-22
    str     x0, [x11]
    mov     x0, #0
    ret
.Lmap_overflow:
    mov     x0, #-75
    str     x0, [x11]
    mov     x0, #0
    ret
.Lmap_bad_status:
    mov     x0, #102
    mov     x8, #94
    svc     #0
    brk     #0
.size __rt_page_map,.-__rt_page_map

.p2align 2
.global __rt_page_protect
.type __rt_page_protect,%function
__rt_page_protect: // x0=owner, x1=PageAccess, x2=status ptr, x3=status len
    cmp     x3, #1
    b.lt    .Lprotect_bad_status
    mov     x14, x0
    mov     x15, x2
    mov     x16, x1
    cbz     x14, .Lprotect_invalid
    ldr     x9, [x14, #24]
    movz    x10, #0x4150
    movk    x10, #0x504d, lsl #16
    cmp     x9, x10
    b.ne    .Lprotect_invalid
    cmp     x16, #2
    b.hi    .Lprotect_invalid
    mov     x2, #0
    cbz     x16, .Lprotect_ready
    mov     x2, #1
    cmp     x16, #1
    b.eq    .Lprotect_ready
    mov     x2, #3
.Lprotect_ready:
    ldr     x17, [x14, #32]
    ldr     x1, [x14, #8]
    sub     x1, x1, x17
    add     x0, x14, x17
    mov     x17, x2
    mov     x8, #226
    svc     #0
    tbnz    x0, #63, .Lprotect_sys_error
    str     x17, [x14, #16]
    str     xzr, [x15]
    mov     x0, x14
    ret
.Lprotect_sys_error:
    str     x0, [x15]
    mov     x0, x14
    ret
.Lprotect_invalid:
    mov     x9, #-22
    str     x9, [x15]
    mov     x0, x14
    ret
.Lprotect_bad_status:
    mov     x0, #102
    mov     x8, #94
    svc     #0
    brk     #0
.size __rt_page_protect,.-__rt_page_protect

.p2align 2
.global __rt_page_unmap
.type __rt_page_unmap,%function
__rt_page_unmap: // x0=owner, x1=status ptr, x2=status len -> x0=0 or recovered owner
    cmp     x2, #1
    b.lt    .Lunmap_bad_status
    mov     x14, x0
    mov     x15, x1
    cbz     x14, .Lunmap_empty
    ldr     x9, [x14, #24]
    movz    x10, #0x4150
    movk    x10, #0x504d, lsl #16
    cmp     x9, x10
    b.ne    .Lunmap_invalid
    ldr     x1, [x14, #8]
    mov     x0, x14
    mov     x8, #215
    svc     #0
    tbnz    x0, #63, .Lunmap_sys_error
.Lunmap_empty:
    str     xzr, [x15]
    mov     x0, #0
    ret
.Lunmap_sys_error:
    str     x0, [x15]
    mov     x0, x14
    ret
.Lunmap_invalid:
    mov     x9, #-22
    str     x9, [x15]
    mov     x0, x14
    ret
.Lunmap_bad_status:
    mov     x0, #102
    mov     x8, #94
    svc     #0
    brk     #0
.size __rt_page_unmap,.-__rt_page_unmap

.p2align 2
.global __rt_page_len
.type __rt_page_len,%function
__rt_page_len: // x0=owner -> x0=logical length or -EINVAL
    cbz     x0, .Llen_invalid
    ldr     x1, [x0, #24]
    movz    x2, #0x4150
    movk    x2, #0x504d, lsl #16
    cmp     x1, x2
    b.ne    .Llen_invalid
    ldr     x0, [x0]
    ret
.Llen_invalid:
    mov     x0, #-22
    ret
.size __rt_page_len,.-__rt_page_len

.p2align 2
.global __rt_page_read
.type __rt_page_read,%function
__rt_page_read: // x0=owner, x1=offset -> byte or negative errno
    cbz     x0, .Lread_invalid
    ldr     x2, [x0, #24]
    movz    x3, #0x4150
    movk    x3, #0x504d, lsl #16
    cmp     x2, x3
    b.ne    .Lread_invalid
    tbnz    x1, #63, .Lread_invalid
    ldr     x2, [x0]
    cmp     x1, x2
    b.hs    .Lread_invalid
    ldr     x2, [x0, #16]
    tbz     x2, #0, .Lread_denied
    ldr     x3, [x0, #32]
    add     x0, x0, x3
    ldrb    w0, [x0, x1]
    ret
.Lread_denied:
    mov     x0, #-13
    ret
.Lread_invalid:
    mov     x0, #-22
    ret
.size __rt_page_read,.-__rt_page_read

.p2align 2
.global __rt_page_write
.type __rt_page_write,%function
__rt_page_write: // x0=owner, x1=offset, x2=value -> 0 or negative errno
    cbz     x0, .Lwrite_invalid
    ldr     x3, [x0, #24]
    movz    x4, #0x4150
    movk    x4, #0x504d, lsl #16
    cmp     x3, x4
    b.ne    .Lwrite_invalid
    tbnz    x1, #63, .Lwrite_invalid
    ldr     x3, [x0]
    cmp     x1, x3
    b.hs    .Lwrite_invalid
    cmp     x2, #255
    b.hi    .Lwrite_invalid
    ldr     x3, [x0, #16]
    cmp     x3, #3
    b.ne    .Lwrite_denied
    ldr     x4, [x0, #32]
    add     x0, x0, x4
    strb    w2, [x0, x1]
    mov     x0, #0
    ret
.Lwrite_denied:
    mov     x0, #-13
    ret
.Lwrite_invalid:
    mov     x0, #-22
    ret
.size __rt_page_write,.-__rt_page_write
