# Handwritten x86_64 assembly: 4,000,000 iterations summing a 64-element i64 array (256M elements)
# Uses standard single-accumulator serial loop (`add rax, [rsi + rcx*8]`)
.intel_syntax noprefix
.global _start

.section .text
_start:
    sub rsp, 512            # 64 * 8 bytes array on stack
    mov rsi, rsp
    xor rcx, rcx
.Linit:
    lea rax, [rcx + 1]
    mov [rsi + rcx*8], rax
    inc rcx
    cmp rcx, 64
    jl .Linit

    mov r8, 4000000         # 4,000,000 outer iterations
    xor r9, r9              # grand_total = 0
.Louter:
    xor rax, rax
    xor rcx, rcx
.Linner:
    add rax, [rsi + rcx*8]
    inc rcx
    cmp rcx, 64
    jl .Linner

    add r9, rax
    dec r8
    jnz .Louter

    # Exact checksum: 4,000,000 * (64 * 65 / 2) = 4,000,000 * 2080 = 8,320,000,000
    movabs rax, 8320000000
    cmp r9, rax
    sete dil
    xor dil, 1
    movzx edi, dil
    add rsp, 512
    mov eax, 231
    syscall
