# Temporary B0 Windows handle-based directory iteration.
# Encode with selfhost/tools/generate_windows_directory.py; no assembler at Cargo/runtime.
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

# Dedicated fd namespace 256..383. Table at BSS 0xb00..0xf00 stores allocation
# pointers, NOT HANDLEs. Disjoint from file fds and context snapshots.
# Allocation 262144: +0 HANDLE, +8 state (1=open,2=pending,3=advance,0=EOF,-errno=latched),
# +16 reserved; +24 search HANDLE, +64 wide path scratch, +65536
# WIN32_FIND_DATAW scratch (1024 used; cFileName @44), +131072 converted
# UTF-8 name scratch. No stack frame exceeds a guard page.
.global __rt_host_open_dir
.type __rt_host_open_dir, @function
__rt_host_open_dir:
    FRAME
    xor ebx, ebx
    mov r12, -1
    mov [rsp+336], rdi
    mov [rsp+344], rsi
    QUERY .Lopendir_path, 336, 344, 384, opendir
    movzx eax, BYTE PTR [r14+r15-1]
    cmp eax, 47
    je .Lopendir_invalid
    cmp eax, 92
    je .Lopendir_invalid
    lea rax, [rip+__golda_dir_table]
    xor r13d, r13d
.Lopendir_slot:
    cmp QWORD PTR [rax+r13*8], 0
    je .Lopendir_available
    inc r13
    cmp r13, 128
    jb .Lopendir_slot
    mov rax, -24
    jmp .Lopendir_cleanup
.Lopendir_available:
    xor ecx, ecx
    mov edx, 262144
    mov r8d, 0x3000
    mov r9d, 4
    WIN VirtualAlloc
    test rax, rax
    jz .Lopendir_oom
    mov rbx, rax
    CONVERT .Lopendir_convert, 336, 344, 384, 64, opendir
    lea rcx, [rbx+64]
    mov edx, 0x81
    mov r8d, 7
    xor r9d, r9d
    mov QWORD PTR [rsp+32], 3
    mov QWORD PTR [rsp+40], 0x02200000
    mov QWORD PTR [rsp+48], 0
    WIN CreateFileW
    cmp rax, -1
    je .Lopendir_api_error
    mov r12, rax
    mov rcx, r12
    WIN GetFileType
    test eax, eax
    jz .Lopendir_api_error
    cmp eax, 1
    jne .Lopendir_unsupported
    mov rcx, r12
    mov edx, 9
    lea r8, [rsp+256]
    mov QWORD PTR [rsp+256], 0
    mov r9d, 8
    WIN GetFileInformationByHandleEx
    test eax, eax
    jz .Lopendir_api_error
    test DWORD PTR [rsp+256], 0x400
    jnz .Lopendir_unsupported
    cmp DWORD PTR [rsp+260], 0
    jne .Lopendir_unsupported
    test DWORD PTR [rsp+256], 0x10
    jz .Lopendir_not_dir
    mov [rbx], r12
    mov QWORD PTR [rbx+8], 1
    mov QWORD PTR [rbx+16], 0
    mov QWORD PTR [rbx+24], 0
    lea rax, [rip+__golda_dir_table]
    mov [rax+r13*8], rbx
    lea rax, [r13+256]
    RETURN
.Lopendir_api_error:
    MAP_ERROR .Lopendir_api
    jmp .Lopendir_cleanup
.Lopendir_invalid: mov rax, -22
    jmp .Lopendir_cleanup
.Lopendir_long: mov rax, -36
    jmp .Lopendir_cleanup
.Lopendir_encoding: mov rax, -84
    jmp .Lopendir_cleanup
.Lopendir_oom: mov rax, -12
    jmp .Lopendir_cleanup
.Lopendir_not_dir: mov rax, -20
    jmp .Lopendir_cleanup
.Lopendir_unsupported: mov rax, -95
.Lopendir_cleanup:
    mov [rsp+328], rax
    cmp r12, -1
    je .Lopendir_free
    mov rcx, r12
    WIN CloseHandle
    test eax, eax
    jz .Lopendir_fatal
.Lopendir_free:
    test rbx, rbx
    jz .Lopendir_done
    mov rcx, rbx
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .Lopendir_fatal
.Lopendir_done:
    mov rax, [rsp+328]
    RETURN
.Lopendir_fatal:
    mov ecx, 103
    WIN ExitProcess
    ud2
.size __rt_host_open_dir, .-__rt_host_open_dir

.global __rt_host_read_dir
.type __rt_host_read_dir, @function
__rt_host_read_dir:
    FRAME
    cmp rdx, 24
    jb .Lread_invalid
    cmp rdx, 131092
    ja .Lread_invalid
    mov r13, rsi
    mov r14, rdx
    cmp rdi, 256
    jb .Lread_not_directory
    cmp rdi, 383
    ja .Lread_badfd
    sub rdi, 256
    lea rax, [rip+__golda_dir_table]
    mov rbx, [rax+rdi*8]
    test rbx, rbx
    jz .Lread_badfd
    lea r12, [rbx+65536]
    mov rax, [rbx+8]
    test rax, rax
    jle .Lread_return
    cmp rax, 1
    je .Lread_open
    cmp rax, 3
    je .Lread_advance
    # state 2: current entry is ready; check for dots, else emit one record.
    jmp .Lread_check
.Lread_open:
    # state 1: append "\*" to the cached wide path, open the search.
    xor rcx, rcx
.Lread_path_scan:
    cmp WORD PTR [rbx+64+rcx], 0
    je .Lread_path_end
    add rcx, 2
    jmp .Lread_path_scan
.Lread_path_end:
    mov WORD PTR [rbx+64+rcx], 0x005c
    mov WORD PTR [rbx+64+rcx+2], 0x002a
    mov WORD PTR [rbx+64+rcx+4], 0
    lea rdx, [rbx+65536]
    lea rcx, [rbx+64]
    WIN FindFirstFileW
    cmp rax, -1
    je .Lread_first_error
    mov [rbx+24], rax
    mov QWORD PTR [rbx+8], 2
    jmp .Lread_check
.Lread_advance:
    # state 3: advance to the next entry before checking.
    mov rcx, [rbx+24]
    lea rdx, [r12]
    WIN FindNextFileW
    test eax, eax
    jz .Lread_next_fail
    mov QWORD PTR [rbx+8], 2
    jmp .Lread_check
.Lread_check:
    # WIN32_FIND_DATAW.cFileName is WCHAR[260] at byte 44. Skip only
    # the complete names "." and "..", not a prefix such as "..log".
    lea rdi, [r12+44]
    mov eax, [rdi]
    cmp eax, 0x0000002e
    je .Lread_advance
    cmp eax, 0x002e002e
    jne .Lread_emit
    cmp WORD PTR [rdi+4], 0
    je .Lread_advance
.Lread_emit:
    xor ecx, ecx
.Lread_name_scan:
    cmp WORD PTR [rdi+rcx*2], 0
    je .Lread_name_end
    inc ecx
    cmp ecx, 260
    jae .Lread_malformed
    jmp .Lread_name_scan
.Lread_name_end:
    test ecx, ecx
    jz .Lread_malformed
    mov r15, rcx
    mov r9, r15
    mov ecx, 65001
    mov edx, 0x80
    mov r8, rdi
    # CP_UTF8 requires both default-character arguments to be NULL even
    # when querying the required size.
    mov QWORD PTR [rsp+32], 0
    mov QWORD PTR [rsp+40], 0
    mov QWORD PTR [rsp+48], 0
    mov QWORD PTR [rsp+56], 0
    WIN WideCharToMultiByte
    test eax, eax
    jz .Lread_api_error
    cmp eax, 131068
    ja .Lread_malformed
    mov [rsp+272], rax
    add rax, 24
    cmp rax, r14
    ja .Lread_short
    mov ecx, 65001
    mov edx, 0x80
    mov r8, rdi
    mov r9, r15
    lea rax, [rbx+131072]
    mov [rsp+32], rax
    mov rax, [rsp+272]
    mov [rsp+40], rax
    mov QWORD PTR [rsp+48], 0
    mov QWORD PTR [rsp+56], 0
    WIN WideCharToMultiByte
    test eax, eax
    jz .Lread_api_error
    cmp rax, [rsp+272]
    jne .Lread_malformed
    # Commit exactly one record only AFTER complete successful conversion.
    mov DWORD PTR [r13], 0x31445747
    lea rax, [rax+24]
    mov [r13+4], eax
    mov edx, [r12+0]
    mov [r13+8], edx
    mov edx, [rsp+272]
    mov [r13+12], edx
    mov DWORD PTR [r13+16], 1
    mov DWORD PTR [r13+20], 1
    mov [rsp+280], rax
    lea rdi, [r13+24]
    lea rsi, [rbx+131072]
    mov rcx, [rsp+272]
    rep movsb
    mov QWORD PTR [rbx+8], 3
    mov rax, [rsp+280]
    jmp .Lread_return
.Lread_next_fail:
    WIN GetLastError
    cmp eax, 18
    je .Lread_eof
    MAP_ERROR .Lread_advance, 1
    jmp .Lread_latch
.Lread_first_error:
    WIN GetLastError
    cmp eax, 18
    je .Lread_eof
    MAP_ERROR .Lread_first, 1
    jmp .Lread_latch
.Lread_api_error:
    MAP_ERROR .Lread_api
    jmp .Lread_latch
.Lread_malformed: mov rax, -5
.Lread_latch:
    # Latch the negative errno before FindClose overwrites eax with BOOL.
    mov [rbx+8], rax
    mov rcx, [rbx+24]
    test rcx, rcx
    jz .Lread_return
    WIN FindClose
    test eax, eax
    jz .Lread_fatal
    mov QWORD PTR [rbx+24], 0
    mov rax, [rbx+8]
    jmp .Lread_return
.Lread_eof:
    mov rcx, [rbx+24]
    test rcx, rcx
    jz .Lread_eof_done
    WIN FindClose
    test eax, eax
    jz .Lread_fatal
    mov QWORD PTR [rbx+24], 0
.Lread_eof_done:
    mov QWORD PTR [rbx+8], 0
    xor eax, eax
    jmp .Lread_return
.Lread_fatal:
    mov ecx, 103
    WIN ExitProcess
    ud2
.Lread_short: mov rax, -34
    jmp .Lread_return
.Lread_invalid: mov rax, -22
    jmp .Lread_return
.Lread_not_directory:
    cmp rdi, 3
    jb .Lread_badfd
    cmp rdi, 255
    ja .Lread_badfd
    lea rax, [rip+__golda_fd_table]
    cmp QWORD PTR [rax+rdi*8], 0
    je .Lread_badfd
    mov rax, -20
    jmp .Lread_return
.Lread_badfd: mov rax, -9
.Lread_return:
    RETURN
.size __rt_host_read_dir, .-__rt_host_read_dir

# Directory slots retired before cleanup; file-close semantics remain unchanged.
.global __rt_host_close
.type __rt_host_close, @function
__rt_host_close:
    FRAME
    cmp rdi, 256
    jb .Lclose_file
    cmp rdi, 383
    ja .Lclose_badfd
    sub rdi, 256
    lea rax, [rip+__golda_dir_table]
    mov rbx, [rax+rdi*8]
    test rbx, rbx
    jz .Lclose_badfd
    mov QWORD PTR [rax+rdi*8], 0
    mov rcx, [rbx+24]
    test rcx, rcx
    jz .Lclose_dir_handle
    WIN FindClose
.Lclose_dir_handle:
    mov rcx, [rbx]
    WIN CloseHandle
    test eax, eax
    jz .Lclose_directory_error
    xor eax, eax
    jmp .Lclose_free
.Lclose_directory_error:
    MAP_ERROR .Lclose_directory
.Lclose_free:
    mov [rsp+328], rax
    mov rcx, rbx
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .Lclose_fatal
    mov rax, [rsp+328]
    jmp .Lclose_return
.Lclose_file:
    cmp rdi, 3
    jb .Lclose_badfd
    cmp rdi, 255
    ja .Lclose_badfd
    lea rax, [rip+__golda_fd_table]
    mov rcx, [rax+rdi*8]
    test rcx, rcx
    jz .Lclose_badfd
    mov QWORD PTR [rax+rdi*8], 0
    WIN CloseHandle
    test eax, eax
    jz .Lclose_file_error
    xor eax, eax
    jmp .Lclose_return
.Lclose_file_error:
    MAP_ERROR .Lclose_file
    jmp .Lclose_return
.Lclose_badfd: mov rax, -9
    jmp .Lclose_return
.Lclose_fatal:
    mov ecx, 103
    WIN ExitProcess
    ud2
.Lclose_return:
    RETURN
.size __rt_host_close, .-__rt_host_close
.section .note.GNU-stack,"",@progbits
