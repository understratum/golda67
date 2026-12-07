# Temporary B0 descriptor metadata/random-access encodings; no assembler in Cargo/runtime.
# Regenerate selfhost/tools/generate_windows_metadata.py; retire all into Golda at R7/R10.
.intel_syntax noprefix
.text
.macro FRAME
    push rbp
    mov rbp, rsp
    push rbx
    push r12
    push r13
    push r14
    push r15
    and rsp, -16
    sub rsp, 256
    movdqu [rsp+64], xmm0
    movdqu [rsp+80], xmm1
    movdqu [rsp+96], xmm2
    movdqu [rsp+112], xmm3
    movdqu [rsp+128], xmm4
    movdqu [rsp+144], xmm5
.endm
.macro RETURN
    movdqu xmm0, [rsp+64]
    movdqu xmm1, [rsp+80]
    movdqu xmm2, [rsp+96]
    movdqu xmm3, [rsp+112]
    movdqu xmm4, [rsp+128]
    movdqu xmm5, [rsp+144]
    lea rsp, [rbp-40]
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret
.endm
.macro WIN name
    call QWORD PTR [rip+__win_\name]
.endm
# Explicit normalized errno subset. Capture GetLastError BEFORE other API calls.
.macro MAP_ERROR prefix, captured=0
.if !\captured
    WIN GetLastError
.endif
    cmp eax, 2
    je \prefix\()_enoent
    cmp eax, 3
    je \prefix\()_enoent
    cmp eax, 4
    je \prefix\()_emfile
    cmp eax, 5
    je \prefix\()_eacces
    cmp eax, 6
    je \prefix\()_ebadf
    cmp eax, 8
    je \prefix\()_enomem
    cmp eax, 14
    je \prefix\()_enomem
    cmp eax, 32
    je \prefix\()_ebusy
    cmp eax, 33
    je \prefix\()_ebusy
    cmp eax, 39
    je \prefix\()_enospc
    cmp eax, 112
    je \prefix\()_enospc
    cmp eax, 80
    je \prefix\()_eexist
    cmp eax, 183
    je \prefix\()_eexist
    cmp eax, 131
    je \prefix\()_einval
    cmp eax, 534
    je \prefix\()_overflow
    cmp eax, 50
    je \prefix\()_unsupported
    cmp eax, 1
    je \prefix\()_unsupported
    cmp eax, 19
    je \prefix\()_readonly
    cmp eax, 87
    je \prefix\()_einval
    cmp eax, 123
    je \prefix\()_einval
    cmp eax, 206
    je \prefix\()_enametoolong
    cmp eax, 1113
    je \prefix\()_eilseq
    cmp eax, 109
    je \prefix\()_epipe
    cmp eax, 232
    je \prefix\()_epipe
    cmp eax, 995
    je \prefix\()_ecanceled
    mov rax, -5
    jmp \prefix\()_mapped
\prefix\()_enoent: mov rax, -2
    jmp \prefix\()_mapped
\prefix\()_emfile: mov rax, -24
    jmp \prefix\()_mapped
\prefix\()_eacces: mov rax, -13
    jmp \prefix\()_mapped
\prefix\()_ebadf: mov rax, -9
    jmp \prefix\()_mapped
\prefix\()_enomem: mov rax, -12
    jmp \prefix\()_mapped
\prefix\()_ebusy: mov rax, -16
    jmp \prefix\()_mapped
\prefix\()_enospc: mov rax, -28
    jmp \prefix\()_mapped
\prefix\()_eexist: mov rax, -17
    jmp \prefix\()_mapped
\prefix\()_einval: mov rax, -22
    jmp \prefix\()_mapped
\prefix\()_enametoolong: mov rax, -36
    jmp \prefix\()_mapped
\prefix\()_eilseq: mov rax, -84
    jmp \prefix\()_mapped
\prefix\()_epipe: mov rax, -32
    jmp \prefix\()_mapped
\prefix\()_overflow: mov rax, -75
    jmp \prefix\()_mapped
\prefix\()_unsupported: mov rax, -95
    jmp \prefix\()_mapped
\prefix\()_readonly: mov rax, -30
    jmp \prefix\()_mapped
\prefix\()_ecanceled: mov rax, -125
\prefix\()_mapped:
.endm
# Only privately owned disk files, not borrowed std/foreign handles. Preserve
# full HANDLE width and Win64 nonvolatiles. Failure never publishes metadata.
.macro PRIVATE prefix, kind_error
    cmp rdi, 3
    jb \prefix\()_badfd
    cmp rdi, 255
    ja \prefix\()_badfd
    lea rax, [rip+__golda_fd_table]
    mov r12, [rax+rdi*8]
    test r12, r12
    jz \prefix\()_badfd
    mov rcx, r12
    WIN GetFileType
    test eax, eax
    jz \prefix\()_api_error
    cmp eax, 1
    jne \prefix\()_not_disk
    jmp \prefix\()_disk
\prefix\()_not_disk:
    mov rax, \kind_error
    jmp \prefix\()_return
\prefix\()_disk:
.endm
.macro END_HELPER name
.L\name\()_api_error:
    MAP_ERROR .L\name\()_api
    jmp .L\name\()_return
.L\name\()_invalid:
    mov rax, -22
    jmp .L\name\()_return
.L\name\()_badfd:
    mov rax, -9
.L\name\()_return:
    RETURN
.size \name, .-\name
.endm

.global __rt_host_seek
.type __rt_host_seek, @function
__rt_host_seek:
    FRAME
    # Validate descriptor first, then signed displacement/start and full whence.
    cmp rdi, 3
    jb .L__rt_host_seek_badfd
    cmp rdi, 255
    ja .L__rt_host_seek_badfd
    cmp rdx, 2
    ja .L__rt_host_seek_invalid
    test rdx, rdx
    jnz .Lseek_origin
    test rsi, rsi
    js .L__rt_host_seek_invalid
.Lseek_origin:
    mov r13, rsi
    mov r14, rdx
    PRIVATE .L__rt_host_seek, -29
    mov rcx, r12
    mov rdx, r13
    lea r8, [rsp+160]
    mov QWORD PTR [rsp+160], 0
    mov r9, r14
    WIN SetFilePointerEx
    test eax, eax
    jz .L__rt_host_seek_api_error
    mov rax, [rsp+160]
    test rax, rax
    jns .L__rt_host_seek_return
    mov rax, -75
    jmp .L__rt_host_seek_return
END_HELPER __rt_host_seek

.global __rt_host_truncate
.type __rt_host_truncate, @function
__rt_host_truncate:
    FRAME
    cmp rdi, 3
    jb .L__rt_host_truncate_badfd
    cmp rdi, 255
    ja .L__rt_host_truncate_badfd
    test rsi, rsi
    js .L__rt_host_truncate_invalid
    mov [rsp+160], rsi
    PRIVATE .L__rt_host_truncate, -29
    mov rcx, r12
    mov edx, 6
    lea r8, [rsp+160]
    mov r9d, 8
    # FileEndOfFileInfo changes EOF WITHOUT changing the current file pointer.
    WIN SetFileInformationByHandle
    test eax, eax
    jz .L__rt_host_truncate_api_error
    xor eax, eax
    jmp .L__rt_host_truncate_return
END_HELPER __rt_host_truncate

.global __rt_host_fstat
.type __rt_host_fstat, @function
__rt_host_fstat:
    FRAME
    cmp rdi, 3
    jb .L__rt_host_fstat_badfd
    cmp rdi, 255
    ja .L__rt_host_fstat_badfd
    cmp rdx, 64
    jb .L__rt_host_fstat_invalid
    mov r13, rsi
    PRIVATE .L__rt_host_fstat, -95
    # BY_HANDLE_FILE_INFORMATION: 52-byte private local output, zeroed first.
    pxor xmm0, xmm0
    movdqu [rsp+160], xmm0
    movdqu [rsp+176], xmm0
    movdqu [rsp+192], xmm0
    mov DWORD PTR [rsp+208], 0
    mov rcx, r12
    lea rdx, [rsp+160]
    WIN GetFileInformationByHandle
    test eax, eax
    jz .L__rt_host_fstat_api_error
    mov eax, [rsp+192]
    shl rax, 32
    mov edx, [rsp+196]
    or rax, rdx
    test rax, rax
    js .Lfstat_overflow
    # GWM1 64-byte Windows-only record. Never masquerade as Linux struct stat.
    mov DWORD PTR [r13], 0x314d5747
    mov DWORD PTR [r13+4], 64
    mov [r13+24], rax
    mov eax, [rsp+160]
    mov [r13+8], eax
    mov eax, [rsp+188]
    mov [r13+12], eax
    mov eax, [rsp+204]
    shl rax, 32
    mov edx, [rsp+208]
    or rax, rdx
    mov [r13+16], rax
    mov eax, [rsp+200]
    mov [r13+32], eax
    mov DWORD PTR [r13+36], 1
    mov rax, [rsp+164]
    mov [r13+40], rax
    mov rax, [rsp+172]
    mov [r13+48], rax
    mov rax, [rsp+180]
    mov [r13+56], rax
    mov eax, 64
    jmp .L__rt_host_fstat_return
.Lfstat_overflow:
    mov rax, -75
    jmp .L__rt_host_fstat_return
END_HELPER __rt_host_fstat
.section .note.GNU-stack,"",@progbits
