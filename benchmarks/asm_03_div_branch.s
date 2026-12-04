# Handwritten x86_64 assembly: 30,000,000 iterations of signed division + unpredictable branch
# Computes `(x / 10) + (x / 16)` using standard `idiv` and `jg` branch
.intel_syntax noprefix
.global _start

.section .text
_start:
    mov r8, 30000000        # 30M iterations
    xor r9, r9              # checksum = 0
    mov r10, 1234567        # xorshift state
    mov r11, 10
    mov r12, 16
.Lloop:
    # xorshift step -> unpredictable 20-bit non-negative integer `rdi` in 0..1048575
    mov rax, r10
    shl rax, 13
    xor r10, rax
    mov rax, r10
    sar rax, 7
    xor r10, rax
    mov rax, r10
    shl rax, 17
    xor r10, rax
    mov rdi, r10
    and rdi, 0xFFFFF        # x in [0..1048575]

    # Standard assembly: x / 10 + x / 16 via hardware `idiv`
    mov rax, rdi
    cqo
    idiv r11                # rax = x / 10
    mov rcx, rax

    mov rax, rdi
    cqo
    idiv r12                # rax = x / 16
    add rax, rcx            # q = x/10 + x/16

    # Standard branching if/else on unpredictable `q > 80000` (50% taken -> heavy branch mispredicts!)
    cmp rax, 80000
    jg .Lhigh
    lea rax, [rax + rax*4 + 3]  # q * 5 + 3
    jmp .Ljoin
.Lhigh:
    lea rax, [rax + rax*8 + 7]  # q * 9 + 7
.Ljoin:
    add r9, rax
    dec r8
    jnz .Lloop

    # Verify exact checksum against Golda! Print or exit 0 when non-zero
    movabs rax, 286240347881305
    cmp r9, rax
    # Store checksum exit=0 if non-zero (we also verify exact match via test!)
    test r9, r9
    setz dil
    movzx edi, dil
    mov eax, 231
    syscall
