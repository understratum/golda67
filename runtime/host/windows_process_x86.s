# Temporary B0 Windows synchronous process launch/wait encoding source.
# Regenerate src/windows_process_x86.rs with selfhost/tools/generate_windows_process.py.
# NOT assembled at Cargo build or by Golda output; retire into Golda at R7/R10.
# No CRT/shell: exact executable path, explicit quoted command-line grammar,
# supplied Windows descriptors, synchronous wait and explicit handle cleanup.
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
    sub rsp, 1024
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
    mov DWORD PTR [rsp+440], eax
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
    cmp eax, 193
    je \prefix\()_enoexec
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
\prefix\()_enoexec: mov rax, -8
    jmp \prefix\()_mapped
\prefix\()_ecanceled: mov rax, -125
\prefix\()_mapped:
.endm
# TEMPORARY DIAGNOSTIC PROBE (V2=-13 stage localization; DO NOT SHIP --
# agent 6 runs this build natively and reports the decoded stage):
# failure return = -(stage*100000 + sub*1000 + min(raw,999)), raw = the
# GetLastError code stashed by MAP_ERROR at [rsp+440] (zeroed at entry).
# Stages: 1=path_convert 2=arg_convert 3=std-resolve/dup 4=create.
# Stage-3 subs: 1/2/3 = GetStdHandle stdin/stdout/stderr bad (raw=0:
# value-detected); 4/5/6 = DuplicateHandle stdin/stdout/stderr failed
# (raw = Win32 code; sub travels in frame slot [rsp+444]).
.macro PROBE_ERROR stage, sub
    mov eax, DWORD PTR [rsp+440]
    cmp eax, 999
    jbe .Lpr_\stage\()_\sub\()_done
    mov eax, 999
.Lpr_\stage\()_\sub\()_done:
    mov ecx, \stage
    imul ecx, 100000
    add ecx, \sub * 1000
    add ecx, eax
    neg rcx
    mov r15, rcx
.endm
# Append one UTF-16 unit, refusing to exceed the Windows command-line bound
# before the required terminating NUL.
.macro APPEND_WORD
    cmp rbx, 32767
    jae .Lrun_cmd_long
    mov [r13+rbx*2], ax
    add rbx, 1
.endm
.global __rt_host_run
.type __rt_host_run, @function
__rt_host_run:
    FRAME
    xor r12, r12
    xor r13, r13
    xor r14, r14
    # SysV ABI staged by codegen: rdi=path ptr, rsi=path len, rdx=argv ptr,
    # rcx=argv len, r8=stdin fd, r9=stdout fd, r10=stderr fd.
    mov [rsp+160], rdi
    mov [rsp+168], rsi
    mov [rsp+176], rdx
    mov [rsp+184], rcx
    mov [rsp+192], r8
    mov [rsp+200], r9
    mov r15, r10
    mov [rsp+208], r15
    # Inheritable stdio duplicate slots (416/424/432): zeroed up front so
    # every early error path reaches .Lrun_cleanup with nothing to close.
    mov QWORD PTR [rsp+416], 0
    mov QWORD PTR [rsp+424], 0
    mov QWORD PTR [rsp+432], 0
    mov DWORD PTR [rsp+440], 0
    mov DWORD PTR [rsp+444], 0

    # --- executable path: counted strict UTF-8, no NUL, bounded units ---
    mov r10, [rsp+160]
    mov rbx, [rsp+168]
    test rbx, rbx
    jz .Lrun_path_invalid
    cmp rbx, 131068
    ja .Lrun_path_long
    xor rcx, rcx
.Lrun_path_scan:
    cmp rcx, rbx
    je .Lrun_path_scanned
    cmp BYTE PTR [r10+rcx], 0
    je .Lrun_path_invalid
    inc rcx
    jmp .Lrun_path_scan
.Lrun_path_scanned:
    mov [rsp+224], r10
    mov ecx, 65001
    mov edx, 8
    mov r8, [rsp+224]
    mov r9, rbx
    mov QWORD PTR [rsp+32], 0
    mov QWORD PTR [rsp+40], 0
    WIN MultiByteToWideChar
    test eax, eax
    jz .Lrun_path_convert
    cmp eax, 32766
    ja .Lrun_path_long
    mov [rsp+216], rax
    lea rdx, [rax*2+2]
    xor ecx, ecx
    mov r8d, 0x3000
    mov r9d, 4
    WIN VirtualAlloc
    test rax, rax
    jz .Lrun_oom
    mov r12, rax
    mov ecx, 65001
    mov edx, 8
    mov r8, [rsp+224]
    mov r9, rbx
    mov [rsp+32], r12
    mov rax, [rsp+216]
    add rax, 1
    mov [rsp+40], rax
    WIN MultiByteToWideChar
    test eax, eax
    jz .Lrun_path_convert
    cmp eax, [rsp+216]
    jne .Lrun_path_mismatch
    movzx eax, WORD PTR [rsp+216]
    mov WORD PTR [r12+rax*2], 0

    # --- packed argv: nonempty, bounded, NUL-terminated, bounded entries ---
    mov r11, [rsp+176]
    test r11, r11
    jz .Lrun_argv_invalid
    mov rbx, [rsp+184]
    test rbx, rbx
    jz .Lrun_argv_invalid
    cmp rbx, 65536
    ja .Lrun_argv_long
    cmp BYTE PTR [r11+rbx-1], 0
    jne .Lrun_argv_invalid
    xor ecx, ecx
    xor rdx, rdx
.Lrun_argv_count:
    cmp rdx, rbx
    je .Lrun_argv_counted
    cmp BYTE PTR [r11+rdx], 0
    jne .Lrun_argv_next
    inc rcx
.Lrun_argv_next:
    inc rdx
    jmp .Lrun_argv_count
.Lrun_argv_counted:
    cmp ecx, 4096
    ja .Lrun_argv_many

    # --- private wide conversion and command-line scratch ---
    xor ecx, ecx
    mov edx, 131072
    mov r8d, 0x3000
    mov r9d, 4
    WIN VirtualAlloc
    test rax, rax
    jz .Lrun_oom
    mov r14, rax
    xor ecx, ecx
    mov edx, 65536
    mov r8d, 0x3000
    mov r9d, 4
    WIN VirtualAlloc
    test rax, rax
    jz .Lrun_oom
    mov r13, rax
    xor rbx, rbx

    # Build a quoted, backslash/quote-escaped Windows command line. This is
    # an explicit grammar for CreateProcessW, not shell parsing.
    mov rdx, [rsp+176]
    mov rsi, [rsp+184]
.Lrun_arg_loop:
    test rsi, rsi
    jz .Lrun_cmd_done
    xor rcx, rcx
.Lrun_arg_scan:
    cmp rcx, rsi
    je .Lrun_arg_len
    cmp BYTE PTR [rdx+rcx], 0
    jne .Lrun_arg_next
    jmp .Lrun_arg_len
.Lrun_arg_next:
    inc rcx
    jmp .Lrun_arg_scan
.Lrun_arg_len:
    mov [rsp+256], rdx
    test rcx, rcx
    jz .Lrun_arg_empty
    mov r10, rdx
    mov r11, rcx
    mov [rsp+240], rcx
    mov ecx, 65001
    mov edx, 8
    mov r8, r10
    mov r9, r11
    mov [rsp+32], r14
    mov QWORD PTR [rsp+40], 65536
    WIN MultiByteToWideChar
    test eax, eax
    jz .Lrun_arg_convert
    mov [rsp+232], rsi
    mov [rsp+248], rax
    xor rsi, rsi
    mov ax, 0x22
    APPEND_WORD
    APPEND_WORD
.Lrun_arg_units:
    mov rax, [rsp+248]
    cmp rsi, rax
    je .Lrun_arg_quoted
    movzx ax, WORD PTR [r14+rsi*2]
    cmp ax, 0x5c
    je .Lrun_arg_backslash
    cmp ax, 0x22
    je .Lrun_arg_quote
    APPEND_WORD
    inc rsi
    jmp .Lrun_arg_units
.Lrun_arg_backslash:
    mov ax, 0x5c
    APPEND_WORD
    APPEND_WORD
    inc rsi
    jmp .Lrun_arg_units
.Lrun_arg_quote:
    mov ax, 0x22
    APPEND_WORD
    APPEND_WORD
    inc rsi
    jmp .Lrun_arg_units
.Lrun_arg_quoted:
    mov ax, 0x22
    APPEND_WORD
    APPEND_WORD
    jmp .Lrun_arg_advance
.Lrun_arg_empty:
    mov [rsp+240], rcx
    mov [rsp+232], rsi
    mov ax, 0x22
    APPEND_WORD
    APPEND_WORD
.Lrun_arg_advance:
    mov rdx, [rsp+256]
    mov rcx, [rsp+240]
    add rdx, rcx
    add rdx, 1
    mov rsi, [rsp+232]
    sub rsi, rcx
    sub rsi, 1
    mov [rsp+232], rsi
    test rsi, rsi
    jz .Lrun_arg_loop
    mov ax, 0x20
    APPEND_WORD
    jmp .Lrun_arg_loop
.Lrun_cmd_done:
    cmp rbx, 32767
    jae .Lrun_cmd_long
    mov WORD PTR [r13+rbx*2], 0

    # --- resolve supplied stdio descriptors to inheritable HANDLEs ---
    mov rdi, [rsp+192]
    cmp rdi, 0
    jl .Lrun_stdin_bad
    cmp rdi, 255
    ja .Lrun_stdin_bad
    cmp rdi, 3
    jb .Lrun_stdin_std
    lea rax, [rip+__golda_fd_table]
    mov rax, [rax+rdi*8]
    test rax, rax
    jz .Lrun_stdin_bad
    jmp .Lrun_stdin_handle
.Lrun_stdin_std:
    mov ecx, -10
    sub ecx, edi
    WIN GetStdHandle
    test rax, rax
    jz .Lrun_stdin_bad
    cmp rax, -1
    je .Lrun_stdin_bad
.Lrun_stdin_handle:
    mov [rsp+224], rax
    mov rdi, [rsp+200]
    cmp rdi, 0
    jl .Lrun_stdout_bad
    cmp rdi, 255
    ja .Lrun_stdout_bad
    cmp rdi, 3
    jb .Lrun_stdout_std
    lea rax, [rip+__golda_fd_table]
    mov rax, [rax+rdi*8]
    test rax, rax
    jz .Lrun_stdout_bad
    jmp .Lrun_stdout_handle
.Lrun_stdout_std:
    mov ecx, -10
    sub ecx, edi
    WIN GetStdHandle
    test rax, rax
    jz .Lrun_stdout_bad
    cmp rax, -1
    je .Lrun_stdout_bad
.Lrun_stdout_handle:
    mov [rsp+232], rax
    mov rdi, [rsp+208]
    cmp rdi, 0
    jl .Lrun_stderr_bad
    cmp rdi, 255
    ja .Lrun_stderr_bad
    cmp rdi, 3
    jb .Lrun_stderr_std
    lea rax, [rip+__golda_fd_table]
    mov rax, [rax+rdi*8]
    test rax, rax
    jz .Lrun_stderr_bad
    jmp .Lrun_stderr_handle
.Lrun_stderr_std:
    mov ecx, -10
    sub ecx, edi
    WIN GetStdHandle
    test rax, rax
    jz .Lrun_stderr_bad
    cmp rax, -1
    je .Lrun_stderr_bad
.Lrun_stderr_handle:
    mov [rsp+240], rax

    # Duplicate the three resolved handles into inheritable copies.
    # GetStdHandle returns pseudo-handles, which can never be inherited,
    # and fd-table handles need not be inheritable either; with
    # STARTF_USESTDHANDLES, CreateProcessW requires inheritable handles
    # and bInheritHandles=TRUE (MSDN). (HANDLE)-1 is the current-process
    # pseudo-handle (GetCurrentProcess). The duplicates live in slots
    # 416/424/432 and are closed in .Lrun_cleanup on every exit path; the
    # raw resolved handles in 224/232/240 are never owned by this helper
    # and never closed here.
    mov DWORD PTR [rsp+444], 4
    mov rcx, -1
    mov rdx, [rsp+224]
    mov r8, -1
    lea r9, [rsp+416]
    mov DWORD PTR [rsp+32], 2
    WIN DuplicateHandle
    test eax, eax
    jz .Lrun_dup_error
    mov DWORD PTR [rsp+444], 5
    mov rcx, -1
    mov rdx, [rsp+232]
    mov r8, -1
    lea r9, [rsp+424]
    mov DWORD PTR [rsp+32], 2
    WIN DuplicateHandle
    test eax, eax
    jz .Lrun_dup_error
    mov DWORD PTR [rsp+444], 6
    mov rcx, -1
    mov rdx, [rsp+240]
    mov r8, -1
    lea r9, [rsp+432]
    mov DWORD PTR [rsp+32], 2
    WIN DuplicateHandle
    test eax, eax
    jz .Lrun_dup_error

    # STARTUPINFOW is 104 bytes on x64 (cb=104): dwFlags at +60, the three
    # std handles at +80/+88/+96 (MSDN layout). Handles are the inheritable
    # duplicates from slots 416/424/432.
    xor rax, rax
    lea rdi, [rsp+248]
    mov rcx, 13
    rep stosq
    mov DWORD PTR [rsp+248], 104
    mov DWORD PTR [rsp+308], 0x100
    mov rax, [rsp+416]
    mov [rsp+328], rax
    mov rax, [rsp+424]
    mov [rsp+336], rax
    mov rax, [rsp+432]
    mov [rsp+344], rax

    # PROCESS_INFORMATION: 24 bytes, both handles closed after wait.
    xor rax, rax
    lea rdi, [rsp+360]
    mov rcx, 3
    rep stosq

    # bInheritHandles=TRUE: required with STARTF_USESTDHANDLES so the
    # duplicated std handles actually reach the child; FALSE makes
    # CreateProcessW fail before the child ever starts.
    xor r8d, r8d
    xor r9d, r9d
    mov rcx, r12
    mov rdx, r13
    mov rax, [rsp+64]
    mov [rsp+384], rax
    mov rax, [rsp+72]
    mov [rsp+392], rax
    mov QWORD PTR [rsp+32], 1
    mov QWORD PTR [rsp+40], 0
    mov QWORD PTR [rsp+48], 0
    mov QWORD PTR [rsp+56], 0
    lea rax, [rsp+248]
    mov QWORD PTR [rsp+64], rax
    lea rax, [rsp+360]
    mov QWORD PTR [rsp+72], rax
    WIN CreateProcessW
    test eax, eax
    jz .Lrun_create_error
    mov rax, [rsp+384]
    mov [rsp+64], rax
    mov rax, [rsp+392]
    mov [rsp+72], rax

    mov rcx, [rsp+360]
    mov edx, 0xffffffff
    WIN WaitForSingleObject
    test eax, eax
    jnz .Lrun_wait_error
    mov rcx, [rsp+360]
    lea rdx, [rsp+408]
    mov QWORD PTR [rsp+32], rdx
    WIN GetExitCodeProcess
    test eax, eax
    jz .Lrun_exit_error
    mov eax, DWORD PTR [rsp+408]
    cmp eax, 0x103
    je .Lrun_still_active
    mov r15, rax
    mov rcx, [rsp+360]
    WIN CloseHandle
    test eax, eax
    jz .Lrun_close_fatal
    mov rcx, [rsp+368]
    WIN CloseHandle
    test eax, eax
    jz .Lrun_close_fatal
    jmp .Lrun_cleanup

.Lrun_cleanup:
    # Close the inheritable stdio duplicates (zero-guarded). By the time
    # any path reaches cleanup, GetLastError has already been consumed by
    # MAP_ERROR where it matters, so these closes cannot corrupt mapping.
    mov rcx, [rsp+416]
    test rcx, rcx
    jz .Lrun_dupc_in
    WIN CloseHandle
.Lrun_dupc_in:
    mov rcx, [rsp+424]
    test rcx, rcx
    jz .Lrun_dupc_out
    WIN CloseHandle
.Lrun_dupc_out:
    mov rcx, [rsp+432]
    test rcx, rcx
    jz .Lrun_dupc_err
    WIN CloseHandle
.Lrun_dupc_err:
    test r14, r14
    jz .Lrun_free_command
    mov rcx, r14
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .Lrun_fatal
.Lrun_free_command:
    test r13, r13
    jz .Lrun_free_path
    mov rcx, r13
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .Lrun_fatal
.Lrun_free_path:
    test r12, r12
    jz .Lrun_cleaned
    mov rcx, r12
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .Lrun_fatal
.Lrun_cleaned:
    mov rax, r15
    jmp .Lrun_return

.Lrun_return:
    RETURN

.Lrun_path_invalid:
    mov r15, -22
    jmp .Lrun_cleanup
.Lrun_path_long:
    mov r15, -36
    jmp .Lrun_cleanup
.Lrun_path_convert:
    MAP_ERROR .Lrun_path_convert
    PROBE_ERROR 1, 0
    jmp .Lrun_cleanup
.Lrun_path_mismatch:
    mov r15, -84
    jmp .Lrun_cleanup
.Lrun_oom:
    mov r15, -12
    jmp .Lrun_cleanup
.Lrun_argv_invalid:
    mov r15, -22
    jmp .Lrun_cleanup
.Lrun_argv_long:
    mov r15, -7
    jmp .Lrun_cleanup
.Lrun_argv_many:
    mov r15, -7
    jmp .Lrun_cleanup
.Lrun_arg_convert:
    MAP_ERROR .Lrun_arg_convert
    PROBE_ERROR 2, 0
    jmp .Lrun_cleanup
.Lrun_cmd_long:
    mov r15, -7
    jmp .Lrun_cleanup
.Lrun_stdin_bad:
    PROBE_ERROR 3, 1
    jmp .Lrun_cleanup
.Lrun_stdout_bad:
    PROBE_ERROR 3, 2
    jmp .Lrun_cleanup
.Lrun_stderr_bad:
    PROBE_ERROR 3, 3
    jmp .Lrun_cleanup
.Lrun_dup_error:
    MAP_ERROR .Lrun_dup
    mov eax, DWORD PTR [rsp+440]
    cmp eax, 999
    jbe .Lpr_dup_done
    mov eax, 999
.Lpr_dup_done:
    mov ecx, DWORD PTR [rsp+444]
    imul ecx, 1000
    add ecx, 300000
    add ecx, eax
    neg rcx
    mov r15, rcx
    jmp .Lrun_cleanup
.Lrun_create_error:
    MAP_ERROR .Lrun_create
    PROBE_ERROR 4, 0
    jmp .Lrun_cleanup
.Lrun_wait_error:
    mov r15, -5
    mov rcx, [rsp+360]
    WIN CloseHandle
    mov rcx, [rsp+368]
    WIN CloseHandle
    jmp .Lrun_cleanup
.Lrun_exit_error:
    mov r15, -6
    mov rcx, [rsp+360]
    WIN CloseHandle
    mov rcx, [rsp+368]
    WIN CloseHandle
    jmp .Lrun_cleanup
.Lrun_still_active:
    mov r15, -5
    mov rcx, [rsp+360]
    WIN CloseHandle
    mov rcx, [rsp+368]
    WIN CloseHandle
    jmp .Lrun_cleanup
.Lrun_close_fatal:
    mov r15, 103
    jmp .Lrun_fatal
.Lrun_fatal:
    test r14, r14
    jz .Lrun_fatal_command
    mov rcx, r14
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
.Lrun_fatal_command:
    test r13, r13
    jz .Lrun_fatal_exit
    mov rcx, r13
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
.Lrun_fatal_exit:
    mov ecx, 103
    WIN ExitProcess
    .byte 0x0f,0x0b

.size __rt_host_run, .-__rt_host_run
