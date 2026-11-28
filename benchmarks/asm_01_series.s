# Handwritten x86_64 assembly: sum_{i=1}^{n-1} (3*i + 5) for n = 500,000,000
# Assembled directly with `as` + `ld` (zero libc overhead)
.intel_syntax noprefix
.global _start

.section .text
_start:
    mov rdi, 500000000      # n = 500,000,000
    xor rax, rax            # acc = 0
    mov rcx, 1              # i = 1
.Lloop:
    lea rdx, [rcx + rcx*2 + 5] # 3*i + 5
    add rax, rdx
    inc rcx
    cmp rcx, rdi
    jl .Lloop

    # Verify exact checksum 375000001749999992 -> exit 0 if exact, 1 otherwise
    movabs r8, 375000001749999995
    cmp rax, r8
    sete dil
    xor dil, 1
    movzx edi, dil
    mov eax, 231
    syscall
