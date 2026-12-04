# Handwritten x86_64 assembly: 10,000,000 iterations of Brian Kernighan bit-counting loop
.intel_syntax noprefix
.global _start

.section .text
_start:
    mov r8, 10000000        # outer iterations
    xor r9, r9              # total bits
    movabs r10, 0x9E3779B97F4A7C15
    xor r11, r11            # state = 0
.Louter:
    add r11, r10            # state += golden_ratio
    mov rax, r11
    test rax, rax
    jz .Lnext
.Lkern:
    inc r9
    lea rdx, [rax - 1]
    and rax, rdx
    jnz .Lkern
.Lnext:
    dec r8
    jnz .Louter

    # Prevent dead-code: check r9 > 0 -> exit 0
    test r9, r9
    setz dil
    movzx edi, dil
    mov eax, 231
    syscall
