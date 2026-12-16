# Temporary B0 encoding source; NOT assembled at Cargo build or by Golda output.
# Regenerate src/windows_file_x86.rs with selfhost/tools/generate_windows_file.py.
# Retire BOTH this source and generator into Golda at R7/R10. No CRT dependency.
.intel_syntax noprefix
.text

# Win64: [rsp..rsp+63] arguments/home area; XMM0..5 at +64..159;
# private locals +160..255. Less than one guard page, no large stack decrement.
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
\prefix\()_ecanceled: mov rax, -125
\prefix\()_mapped:
.endm
# Find raw HANDLE for numeric fd (already range checked), output RAX.
# 0..2 are borrowed std handles; 3..255 are privately owned non-inheritable files.
.macro HANDLE prefix
    cmp rdi, 3
    jb \prefix\()_std
    lea rax, [rip+__golda_fd_table]
    mov rax, [rax+rdi*8]
    test rax, rax
    jz \prefix\()_badfd
    jmp \prefix\()_handle
\prefix\()_std:
    mov ecx, -10
    sub ecx, edi
    WIN GetStdHandle
    test rax, rax
    jz \prefix\()_badfd
    cmp rax, -1
    je \prefix\()_badfd
\prefix\()_handle:
.endm

.macro OPEN name, exclusive
.global \name
.type \name, @function
\name:
    FRAME
.if \exclusive
    mov edx, 2
.else
    cmp rdx, 3
    ja .L\name\()_invalid
    cmp rdx, 2  # mode 2 is private to host_create_new
    je .L\name\()_invalid
.endif
    mov [rsp+160], rdx
    mov r14, rdi
    mov r15, rsi
    test rsi, rsi
    jz .L\name\()_invalid
    cmp rsi, 131068
    ja .L\name\()_long
    xor ecx, ecx
.L\name\()_scan:
    cmp rcx, r15
    je .L\name\()_scanned
    cmp BYTE PTR [r14+rcx], 0
    je .L\name\()_invalid
    inc rcx
    jmp .L\name\()_scan
.L\name\()_scanned:
    lea r12, [rip+__golda_fd_table]
    mov r13d, 3
.L\name\()_slot:
    cmp QWORD PTR [r12+r13*8], 0
    je .L\name\()_found
    inc r13
    cmp r13, 256
    jb .L\name\()_slot
    mov rax, -24
    jmp .L\name\()_return
.L\name\()_found:
    # MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, explicit_len, NULL,0)
    mov ecx, 65001
    mov edx, 8
    mov r8, r14
    mov r9, r15
    mov QWORD PTR [rsp+32], 0
    mov QWORD PTR [rsp+40], 0
    WIN MultiByteToWideChar
    test eax, eax
    jz .L\name\()_api_error
    cmp eax, 32766
    ja .L\name\()_long
    mov [rsp+168], rax
    xor ecx, ecx
    mov edx, 65536
    mov r8d, 0x3000
    mov r9d, 4
    WIN VirtualAlloc
    test rax, rax
    jz .L\name\()_oom
    mov rbx, rax
    mov ecx, 65001
    mov edx, 8
    mov r8, r14
    mov r9, r15
    mov [rsp+32], rbx
    mov rax, [rsp+168]
    mov [rsp+40], rax
    WIN MultiByteToWideChar
    test eax, eax
    jz .L\name\()_convert_error
    # Strictly fixed output count; fail before CreateFile if OS disagrees.
    cmp rax, [rsp+168]
    jne .L\name\()_conversion_mismatch
    mov WORD PTR [rbx+rax*2], 0
    mov rcx, rbx
    mov edx, 0x80000000
    cmp QWORD PTR [rsp+160], 0
    je .L\name\()_access
    mov edx, 0x40000000
.L\name\()_access:
    mov r8d, 7
    xor r9d, r9d
    mov eax, 3
    cmp QWORD PTR [rsp+160], 0
    je .L\name\()_disposition
    mov eax, 2  # CREATE_ALWAYS: open output and truncate
    cmp QWORD PTR [rsp+160], 1
    je .L\name\()_disposition
    mov eax, 1  # CREATE_NEW: fail if path already exists
    cmp QWORD PTR [rsp+160], 2
    je .L\name\()_disposition
    mov eax, 4
.L\name\()_disposition:
    mov [rsp+32], rax
    mov QWORD PTR [rsp+40], 0x80
    mov QWORD PTR [rsp+48], 0
    WIN CreateFileW
    cmp rax, -1
    je .L\name\()_create_error
    mov r14, rax
    mov r15d, 0
    jmp .L\name\()_dispose
.L\name\()_conversion_mismatch:
    mov r15, -84
    jmp .L\name\()_dispose
.L\name\()_convert_error:
    MAP_ERROR .L\name\()_convert
    mov r15, rax
    jmp .L\name\()_dispose
.L\name\()_create_error:
    MAP_ERROR .L\name\()_create
    mov r15, rax
.L\name\()_dispose:
    mov rcx, rbx
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .L\name\()_fatal
    test r15, r15
    jnz .L\name\()_saved_error
    mov [r12+r13*8], r14
    mov rax, r13
    jmp .L\name\()_return
.L\name\()_saved_error:
    mov rax, r15
    jmp .L\name\()_return
.L\name\()_api_error:
    MAP_ERROR .L\name\()_api
    jmp .L\name\()_return
.L\name\()_invalid: mov rax, -22
    jmp .L\name\()_return
.L\name\()_long: mov rax, -36
    jmp .L\name\()_return
.L\name\()_oom: mov rax, -12
    jmp .L\name\()_return
.L\name\()_fatal:
    mov ecx, 103
    WIN ExitProcess
    ud2
.L\name\()_return:
    RETURN
.size \name, .-\name
.endm
OPEN __rt_host_open, 0
OPEN __rt_host_create_new, 1

.macro IO name, writing
.global \name
.type \name, @function
\name:
    FRAME
    cmp rdi, 255
    ja .L\name\()_badfd
    cmp rcx, rdx
    ja .L\name\()_invalid
    sub rdx, rcx
    cmp r8, rdx
    ja .L\name\()_invalid
    test r8, r8
    jz .L\name\()_empty
    lea r12, [rsi+rcx]
    mov r13, r8
    cmp r13, 65536
    jbe .L\name\()_count
    mov r13d, 65536
.L\name\()_count:
    HANDLE .L\name
    mov rcx, rax
    mov rdx, r12
    mov r8, r13
    lea r9, [rsp+160]
    mov QWORD PTR [rsp+160], 0
    mov QWORD PTR [rsp+32], 0
.if \writing
    WIN WriteFile
.else
    WIN ReadFile
.endif
    test eax, eax
    jz .L\name\()_error
    mov eax, [rsp+160]
    cmp rax, r13
    ja .L\name\()_eio
    jmp .L\name\()_return
.L\name\()_error:
.if !\writing
    WIN GetLastError
    cmp eax, 109
    je .L\name\()_empty
    cmp eax, 38
    je .L\name\()_empty
    MAP_ERROR .L\name\()_io, 1
.else
    MAP_ERROR .L\name\()_io
.endif
    jmp .L\name\()_return
.L\name\()_empty: xor eax, eax
    jmp .L\name\()_return
.L\name\()_badfd: mov rax, -9
    jmp .L\name\()_return
.L\name\()_invalid: mov rax, -22
    jmp .L\name\()_return
.L\name\()_eio: mov rax, -5
.L\name\()_return:
    RETURN
.size \name, .-\name
.endm
IO __rt_host_read, 0
IO __rt_host_write, 1

.global __rt_host_close
.type __rt_host_close, @function
__rt_host_close:
    FRAME
    cmp rdi, 3
    jb .Lclose_badfd
    cmp rdi, 255
    ja .Lclose_badfd
    lea rax, [rip+__golda_fd_table]
    mov rcx, [rax+rdi*8]
    test rcx, rcx
    jz .Lclose_badfd
    # Retire slot exactly once BEFORE close; never retry an ambiguous failure.
    mov QWORD PTR [rax+rdi*8], 0
    WIN CloseHandle
    test eax, eax
    jz .Lclose_error
    xor eax, eax
    jmp .Lclose_return
.Lclose_error:
    MAP_ERROR .Lclose
    jmp .Lclose_return
.Lclose_badfd: mov rax, -9
.Lclose_return:
    RETURN
.size __rt_host_close, .-__rt_host_close
.section .note.GNU-stack,"",@progbits
