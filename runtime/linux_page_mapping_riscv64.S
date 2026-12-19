// Linux RISC-V64 page-mapping runtime helpers. Leaf functions use only the
// caller-saved ABI registers; syscalls use a7 + ECALL. .option norelax keeps
// the helper text self-contained so its exact .text bytes can be embedded.
.option norvc
.option norelax
.text
.p2align 2
.global __rt_page_map
.type __rt_page_map,@function
__rt_page_map: // a0=bytes, a1=status ptr, a2=status len -> a0=owner
    li      t0, 1
    blt     a2, t0, .Lmap_bad_status
    mv      t3, a1
    blez    a0, .Lmap_invalid
    // Walk the original initial stack to AT_PAGESZ. s1 (x9) is initialized
    // by _start and remains untouched by generated functions and helpers.
    mv      t6, s1
    ld      t0, 0(t6)
    addi    t6, t6, 8
    slli    t0, t0, 3
    add     t6, t6, t0
    addi    t6, t6, 8
.Lmap_env:
    ld      t0, 0(t6)
    addi    t6, t6, 8
    bnez    t0, .Lmap_env
.Lmap_auxv:
    ld      t0, 0(t6)
    ld      t1, 8(t6)
    addi    t6, t6, 16
    li      t2, 6
    beq     t0, t2, .Lmap_pagesize
    bnez    t0, .Lmap_auxv
    j       .Lmap_invalid
.Lmap_pagesize:
    mv      t6, t1
    li      t0, 4096
    bltu    t6, t0, .Lmap_invalid
    addi    t0, t6, -1
    and     t1, t6, t0
    bnez    t1, .Lmap_invalid
    mv      t2, t6
    mv      t4, a0
    add     t5, a0, t0
    bltu    t5, a0, .Lmap_overflow
    not     t0, t0
    and     t5, t5, t0
    add     t5, t5, t6
    bltz    t5, .Lmap_overflow
    mv      a0, zero
    mv      a1, t5
    li      a2, 3
    li      a3, 0x22
    li      a4, -1
    mv      a5, zero
    li      a7, 222
    ecall
    bltz    a0, .Lmap_sys_error
    mv      t6, a0
    sd      t4, 0(t6)
    sd      t5, 8(t6)
    li      t0, 3
    sd      t0, 16(t6)
    li      t0, 0x504d4150
    sd      t0, 24(t6)
    sd      t2, 32(t6)
    sd      zero, 0(t3)
    ret
.Lmap_sys_error:
    sd      a0, 0(t3)
    mv      a0, zero
    ret
.Lmap_invalid:
    li      a0, -22
    sd      a0, 0(t3)
    mv      a0, zero
    ret
.Lmap_overflow:
    li      a0, -75
    sd      a0, 0(t3)
    mv      a0, zero
    ret
.Lmap_bad_status:
    li      a0, 102
    li      a7, 94
    ecall
    unimp
.size __rt_page_map,.-__rt_page_map

.p2align 2
.global __rt_page_protect
.type __rt_page_protect,@function
__rt_page_protect: // a0=owner, a1=PageAccess, a2=status ptr, a3=status len
    li      t0, 1
    blt     a3, t0, .Lprotect_bad_status
    mv      t0, a0
    mv      t1, a2
    mv      t2, a1
    beqz    t0, .Lprotect_invalid
    ld      t4, 24(t0)
    li      t5, 0x504d4150
    bne     t4, t5, .Lprotect_invalid
    li      t4, 2
    bltu    t4, t2, .Lprotect_invalid
    mv      t3, zero
    beqz    t2, .Lprotect_ready
    li      t3, 1
    li      t4, 1
    beq     t2, t4, .Lprotect_ready
    li      t3, 3
.Lprotect_ready:
    ld      t4, 32(t0)
    ld      a1, 8(t0)
    sub     a1, a1, t4
    add     a0, t0, t4
    mv      a2, t3
    li      a7, 226
    ecall
    bltz    a0, .Lprotect_sys_error
    sd      t3, 16(t0)
    sd      zero, 0(t1)
    mv      a0, t0
    ret
.Lprotect_sys_error:
    // Failed mprotect leaves the old access metadata unchanged.
    sd      a0, 0(t1)
    mv      a0, t0
    ret
.Lprotect_invalid:
    li      t4, -22
    sd      t4, 0(t1)
    mv      a0, t0
    ret
.Lprotect_bad_status:
    li      a0, 102
    li      a7, 94
    ecall
    unimp
.size __rt_page_protect,.-__rt_page_protect

.p2align 2
.global __rt_page_unmap
.type __rt_page_unmap,@function
__rt_page_unmap: // a0=owner, a1=status ptr, a2=status len -> a0=0 or recovered owner
    li      t0, 1
    blt     a2, t0, .Lunmap_bad_status
    mv      t0, a0
    mv      t1, a1
    beqz    t0, .Lunmap_empty
    ld      t2, 24(t0)
    li      t3, 0x504d4150
    bne     t2, t3, .Lunmap_invalid
    ld      a1, 8(t0)
    mv      a0, t0
    li      a7, 215
    ecall
    bltz    a0, .Lunmap_sys_error
.Lunmap_empty:
    sd      zero, 0(t1)
    mv      a0, zero
    ret
.Lunmap_sys_error:
    sd      a0, 0(t1)
    mv      a0, t0
    ret
.Lunmap_invalid:
    li      t2, -22
    sd      t2, 0(t1)
    mv      a0, t0
    ret
.Lunmap_bad_status:
    li      a0, 102
    li      a7, 94
    ecall
    unimp
.size __rt_page_unmap,.-__rt_page_unmap

.p2align 2
.global __rt_page_len
.type __rt_page_len,@function
__rt_page_len: // a0=owner -> logical length or -EINVAL
    beqz    a0, .Llen_invalid
    ld      t0, 24(a0)
    li      t1, 0x504d4150
    bne     t0, t1, .Llen_invalid
    ld      a0, 0(a0)
    ret
.Llen_invalid:
    li      a0, -22
    ret
.size __rt_page_len,.-__rt_page_len

.p2align 2
.global __rt_page_read
.type __rt_page_read,@function
__rt_page_read: // a0=owner, a1=offset -> byte or negative errno
    beqz    a0, .Lread_invalid
    ld      t0, 24(a0)
    li      t1, 0x504d4150
    bne     t0, t1, .Lread_invalid
    bltz    a1, .Lread_invalid
    ld      t0, 0(a0)
    bgeu    a1, t0, .Lread_invalid
    ld      t0, 16(a0)
    andi    t0, t0, 1
    beqz    t0, .Lread_denied
    ld      t0, 32(a0)
    add     a0, a0, t0
    add     a0, a0, a1
    lbu     a0, 0(a0)
    ret
.Lread_denied:
    li      a0, -13
    ret
.Lread_invalid:
    li      a0, -22
    ret
.size __rt_page_read,.-__rt_page_read

.p2align 2
.global __rt_page_write
.type __rt_page_write,@function
__rt_page_write: // a0=owner, a1=offset, a2=value -> 0 or negative errno
    beqz    a0, .Lwrite_invalid
    ld      t0, 24(a0)
    li      t1, 0x504d4150
    bne     t0, t1, .Lwrite_invalid
    bltz    a1, .Lwrite_invalid
    ld      t0, 0(a0)
    bgeu    a1, t0, .Lwrite_invalid
    li      t0, 255
    bltu    t0, a2, .Lwrite_invalid
    ld      t0, 16(a0)
    li      t1, 3
    bne     t0, t1, .Lwrite_denied
    ld      t0, 32(a0)
    add     t0, a0, t0
    add     t0, t0, a1
    sb      a2, 0(t0)
    mv      a0, zero
    ret
.Lwrite_denied:
    li      a0, -13
    ret
.Lwrite_invalid:
    li      a0, -22
    ret
.size __rt_page_write,.-__rt_page_write
