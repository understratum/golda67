# Temporary B0 Windows no-follow path metadata / no-replace publication.
# Encode with selfhost/tools/generate_windows_path.py; no assembler at Cargo/runtime.
# Retire template, generator and generated Rust into Golda at R7/R10.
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
    sub rsp, 512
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
    cmp eax, 17
    je \prefix\()_cross_device
    cmp eax, 145
    je \prefix\()_not_empty
    cmp eax, 267
    je \prefix\()_not_dir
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
\prefix\()_cross_device: mov rax, -18
    jmp \prefix\()_mapped
\prefix\()_not_empty: mov rax, -39
    jmp \prefix\()_mapped
\prefix\()_not_dir: mov rax, -20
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
# All locals beyond outgoing Win64 arguments and XMM saves. Counted UTF-8 is
# checked again here, independently of optional Golda preflight wrappers.
.macro QUERY prefix, ptr_at, len_at, units_at, name
    mov r14, [rsp+\ptr_at]
    mov r15, [rsp+\len_at]
    test r15, r15
    jz .L\name\()_invalid
    cmp r15, 131068
    ja .L\name\()_long
    xor ecx, ecx
\prefix\()_scan:
    cmp rcx, r15
    je \prefix\()_scanned
    cmp BYTE PTR [r14+rcx], 0
    je .L\name\()_invalid
    inc rcx
    jmp \prefix\()_scan
\prefix\()_scanned:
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
    mov [rsp+\units_at], rax
.endm
.macro CONVERT prefix, ptr_at, len_at, units_at, delta, name
    mov ecx, 65001
    mov edx, 8
    mov r8, [rsp+\ptr_at]
    mov r9, [rsp+\len_at]
    lea rax, [rbx+\delta]
    mov [rsp+32], rax
    mov rax, [rsp+\units_at]
    mov [rsp+40], rax
    WIN MultiByteToWideChar
    test eax, eax
    jz .L\name\()_api_error
    cmp rax, [rsp+\units_at]
    jne .L\name\()_encoding
    mov WORD PTR [rbx+rax*2+\delta], 0
.endm

.macro PATH name, operation
.global \name
.type \name, @function
\name:
    FRAME
    xor ebx, ebx
    mov r12, -1
    mov [rsp+336], rdi
    mov [rsp+344], rsi
    mov [rsp+352], rdx
    mov [rsp+360], rcx
    mov r13, rdx
.if \operation == 0
    cmp rcx, 72
    jb .L\name\()_invalid
.elseif \operation == 2
    cmp rdx, 1
    ja .L\name\()_invalid
.elseif \operation == 3
    # A POSIX mode is a 12-bit permission value: wider or negative cannot be a mode
    # the caller means, so it stays -22 EINVAL exactly as on Linux mkdir(2).
    cmp rdx, 511
    ja .L\name\()_invalid
    # Zero and non-zero modes take the SAME path. Refusing every non-zero mode (-95)
    # made host_mkdir(path, 0o700) fail on Windows where Linux creates the directory,
    # and the parity case path-remove-kind-matrix measures "mkdir with a mode created
    # the name". The mode is dropped at the API call below instead of pre-rejected.
.endif
    QUERY .L\name\()_first, 336, 344, 384, \name
.if \operation == 0
    # Trailing separators are rejected, not allowed to force link traversal.
    movzx eax, BYTE PTR [r14+r15-1]
    cmp eax, 47
    je .L\name\()_invalid
    cmp eax, 92
    je .L\name\()_invalid
.endif
.if \operation == 1
    QUERY .L\name\()_second, 352, 360, 392, \name
.endif
    xor ecx, ecx
.if \operation == 1
    mov edx, 131072
.else
    mov edx, 65536
.endif
    mov r8d, 0x3000
    mov r9d, 4
    WIN VirtualAlloc
    test rax, rax
    jz .L\name\()_oom
    mov rbx, rax
    CONVERT .L\name\()_convert_first, 336, 344, 384, 0, \name
.if \operation == 1
    CONVERT .L\name\()_convert_second, 352, 360, 392, 65536, \name
    mov rcx, rbx
    lea rdx, [rbx+65536]
    # No-replace publication refuses an existing destination, and to Win32 a
    # case-insensitively equal name IS that destination. MoveFileExW(flags=0) answers
    # ERROR_ALREADY_EXISTS for a colliding but different file yet SUCCEEDS when source
    # and target resolve to one file, so the self-rename is refused here, before any
    # mutation, with -17 EEXIST: the code Linux renameat2(RENAME_NOREPLACE) returns.
    # Known gap, not covered by string identity: 8.3 aliases and trailing dot/space
    # variants name the same file too.
    WIN lstrcmpiW
    test eax, eax
    jz .L\name\()_selfrename
    mov rcx, rbx
    lea rdx, [rbx+65536]
    xor r8d, r8d
    # No REPLACE_EXISTING, COPY_ALLOWED or copy/delete fallback.
    WIN MoveFileExW
.elseif \operation == 2
    mov rcx, rbx
    cmp QWORD PTR [rsp+352], 0
    jne .L\name\()_remove_directory
    WIN DeleteFileW
    jmp .L\name\()_removed
.L\name\()_remove_directory:
    WIN RemoveDirectoryW
.L\name\()_removed:
.elseif \operation == 3
    mov rcx, rbx
    # MODE MASKED TO ZERO, NEVER FORWARDING IT. dwFlagsAndAttributes is an ATTRIBUTE
    # word, not a permission word: 0o700 would arrive as FILE_ATTRIBUTE_DIRECTORY|
    # FILE_ATTRIBUTE_ARCHIVE and 0o100 as FILE_ATTRIBUTE_ENCRYPTED. So the requested
    # bits are dropped here and the new directory inherits the parent DACL; Windows
    # applies no POSIX permission bits. Parity is on created + visible, not on mode.
    xor edx, edx
    WIN CreateDirectoryW
.else
    mov rcx, rbx
    mov edx, 0x80
    mov r8d, 7
    xor r9d, r9d
    mov QWORD PTR [rsp+32], 3
    mov QWORD PTR [rsp+40], 0x02200000
    mov QWORD PTR [rsp+48], 0
    WIN CreateFileW
    cmp rax, -1
    je .L\name\()_api_error
    mov r12, rax
    mov rcx, r12
    WIN GetFileType
    test eax, eax
    jz .L\name\()_api_error
    cmp eax, 1
    jne .L\name\()_unsupported
    pxor xmm0, xmm0
    movdqu [rsp+256], xmm0
    movdqu [rsp+272], xmm0
    movdqu [rsp+288], xmm0
    mov DWORD PTR [rsp+304], 0
    mov QWORD PTR [rsp+312], 0
    mov rcx, r12
    lea rdx, [rsp+256]
    WIN GetFileInformationByHandle
    test eax, eax
    jz .L\name\()_api_error
    mov rcx, r12
    mov edx, 9
    lea r8, [rsp+312]
    mov r9d, 8
    WIN GetFileInformationByHandleEx
    test eax, eax
    jz .L\name\()_api_error
    mov eax, [rsp+288]
    shl rax, 32
    mov edx, [rsp+292]
    or rax, rdx
    test rax, rax
    js .L\name\()_overflow
    mov DWORD PTR [rsp+160], 0x31505747
    mov DWORD PTR [rsp+164], 72
    mov [rsp+184], rax
    # TagInfo, not the attributes in the legacy information record, is
    # authoritative for the no-follow final component.
    mov eax, [rsp+312]
    mov [rsp+168], eax
    mov eax, [rsp+284]
    mov [rsp+172], eax
    mov eax, [rsp+300]
    shl rax, 32
    mov edx, [rsp+304]
    or rax, rdx
    mov [rsp+176], rax
    mov eax, [rsp+296]
    mov [rsp+192], eax
    mov DWORD PTR [rsp+196], 1
    mov rax, [rsp+260]
    mov [rsp+200], rax
    mov rax, [rsp+268]
    mov [rsp+208], rax
    mov rax, [rsp+276]
    mov [rsp+216], rax
    mov eax, [rsp+316]
    mov [rsp+224], eax
    mov DWORD PTR [rsp+228], 1
    mov eax, 72
    jmp .L\name\()_cleanup
.endif
    test eax, eax
    jz .L\name\()_api_error
    xor eax, eax
    jmp .L\name\()_cleanup
.L\name\()_api_error:
    MAP_ERROR .L\name\()_api
    jmp .L\name\()_cleanup
.L\name\()_invalid: mov rax, -22
    jmp .L\name\()_cleanup
.L\name\()_long: mov rax, -36
    jmp .L\name\()_cleanup
.L\name\()_encoding: mov rax, -84
    jmp .L\name\()_cleanup
.L\name\()_overflow: mov rax, -75
    jmp .L\name\()_cleanup
.L\name\()_unsupported: mov rax, -95
    jmp .L\name\()_cleanup
.if \operation == 1
.L\name\()_selfrename: mov rax, -17
    jmp .L\name\()_cleanup
.endif
.L\name\()_oom: mov rax, -12
.L\name\()_cleanup:
    mov [rsp+328], rax
    cmp r12, -1
    je .L\name\()_free
    mov rcx, r12
    WIN CloseHandle
    test eax, eax
    jz .L\name\()_fatal
.L\name\()_free:
    test rbx, rbx
    jz .L\name\()_done
    mov rcx, rbx
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .L\name\()_fatal
.L\name\()_done:
    mov rax, [rsp+328]
.if \operation == 0
    cmp rax, 72
    jne .L\name\()_return
    # Publication only AFTER both owned temporary resources are released.
    movdqu xmm0, [rsp+160]
    movdqu [r13], xmm0
    movdqu xmm0, [rsp+176]
    movdqu [r13+16], xmm0
    movdqu xmm0, [rsp+192]
    movdqu [r13+32], xmm0
    movdqu xmm0, [rsp+208]
    movdqu [r13+48], xmm0
    mov rdx, [rsp+224]
    mov [r13+64], rdx
.endif
.L\name\()_return:
    RETURN
.L\name\()_fatal:
    mov ecx, 103
    WIN ExitProcess
    ud2
.size \name, .-\name
.endm
PATH __rt_host_lstat, 0
PATH __rt_host_rename_new, 1
PATH __rt_host_remove, 2
PATH __rt_host_mkdir, 3
.section .note.GNU-stack,"",@progbits
