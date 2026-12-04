# Temporary B0 Windows argv/environment snapshot encoding source.
# Regenerate with selfhost/tools/generate_windows_context.py; NOT a Cargo/runtime dependency.
# Retire template/generator/generated Rust into Golda at R7/R10.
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
# State slots at BSS+0xA00/0xA08: 0=uninitialized, negative=cached error,
# positive=immutable process-lifetime snapshot [count,reserved,ptr/len pairs...].
# No mutable environment API/concurrency/reentrant initialization is supported.
.macro CONTEXT name, env, at
.global \name
.type \name, @function
\name:
    FRAME
    mov [rsp+208], rdi
.if \at
    test rdi, rdi
    js .L\name\()_empty
.endif
.if \env
    lea r15, [rip+__golda_environment]
.else
    lea r15, [rip+__golda_arguments]
.endif
    mov rax, [r15]
    test rax, rax
    jnz .L\name\()_result
    xor r13d, r13d
    mov QWORD PTR [rsp+192], 0
.if \env
    WIN GetEnvironmentStringsW
.else
    WIN GetCommandLineW
.endif
    test rax, rax
    jz .L\name\()_source_error
    mov r12, rax
.if \env
    mov [rsp+192], rax
    # Bound UTF-16 block including its double-NUL terminator to 1Mi units.
    xor ecx, ecx
.L\name\()_block_scan:
    cmp rcx, 1048575
    jae .L\name\()_too_large
    cmp WORD PTR [r12+rcx*2], 0
    jne .L\name\()_block_next
    cmp WORD PTR [r12+rcx*2+2], 0
    je .L\name\()_block_end
.L\name\()_block_next:
    inc rcx
    jmp .L\name\()_block_scan
.L\name\()_block_end:
    lea rax, [r12+rcx*2]
.else
    xor ecx, ecx
.L\name\()_command_scan:
    cmp rcx, 32767
    jae .L\name\()_too_large
    cmp WORD PTR [r12+rcx*2], 0
    je .L\name\()_command_end
    inc rcx
    jmp .L\name\()_command_scan
.L\name\()_command_end:
    lea rax, [r12+rcx*2]
.endif
    mov [rsp+160], rax
    xor ecx, ecx
.if \env
    mov edx, 8388608
.else
    mov edx, 1048576
.endif
    mov r8d, 0x3000
    mov r9d, 4
    WIN VirtualAlloc
    test rax, rax
    jz .L\name\()_oom
    mov r13, rax
.if \env
    lea rax, [r13+0x100010]
.else
    lea rax, [r13+0x80010]
.endif
    mov [rsp+184], rax
    xor ebx, ebx
.L\name\()_token:
.if !\env
    # Golda command-line grammar: space/tab delimit outside quotes; quotes
    # group, even backslashes before quote toggle, odd ones escape quote;
    # doubled quote inside quotes is literal. Uniform rule also for argv[0].
    movzx eax, WORD PTR [r12]
    cmp eax, 32
    je .L\name\()_skip
    cmp eax, 9
    je .L\name\()_skip
.endif
    cmp WORD PTR [r12], 0
    je .L\name\()_success
.if \env
    cmp rbx, 65536
.else
    cmp rbx, 32768
.endif
    jae .L\name\()_too_large
.if \env
    mov rsi, r12
.L\name\()_env_length:
    cmp WORD PTR [r12], 0
    je .L\name\()_env_found
    add r12, 2
    jmp .L\name\()_env_length
.L\name\()_env_found:
    mov rdi, r12
    add r12, 2
.else
    lea rsi, [r13+0xF0000]
    mov rdi, rsi
    xor r14d, r14d
.L\name\()_parse:
    movzx eax, WORD PTR [r12]
    test eax, eax
    jz .L\name\()_parsed
    cmp eax, 34
    je .L\name\()_quote
    cmp eax, 92
    je .L\name\()_slashes
    test r14, r14
    jnz .L\name\()_copy
    cmp eax, 32
    je .L\name\()_parsed
    cmp eax, 9
    je .L\name\()_parsed
.L\name\()_copy:
    mov [rdi], ax
    add rdi, 2
    add r12, 2
    jmp .L\name\()_parse
.L\name\()_slashes:
    xor ecx, ecx
.L\name\()_slash_run:
    inc rcx
    add r12, 2
    cmp WORD PTR [r12], 92
    je .L\name\()_slash_run
    cmp WORD PTR [r12], 34
    jne .L\name\()_all_slashes
    mov rdx, rcx
    shr rcx, 1
    jmp .L\name\()_emit_slashes
.L\name\()_all_slashes:
    xor edx, edx
.L\name\()_emit_slashes:
    test rcx, rcx
    jz .L\name\()_slashes_done
    mov WORD PTR [rdi], 92
    add rdi, 2
    dec rcx
    jmp .L\name\()_emit_slashes
.L\name\()_slashes_done:
    test dl, 1
    jz .L\name\()_parse
    mov WORD PTR [rdi], 34
    add rdi, 2
    add r12, 2
    jmp .L\name\()_parse
.L\name\()_quote:
    test r14, r14
    jz .L\name\()_toggle
    cmp WORD PTR [r12+2], 34
    jne .L\name\()_toggle
    mov WORD PTR [rdi], 34
    add rdi, 2
    add r12, 4
    jmp .L\name\()_parse
.L\name\()_toggle:
    xor r14d, 1
    add r12, 2
    jmp .L\name\()_parse
.L\name\()_parsed:
.endif
    # RSI=wide token start, RDI=end; explicit non-NUL count.
    sub rdi, rsi
    shr rdi, 1
    mov r14, [rsp+184]
    test rdi, rdi
    jz .L\name\()_empty_token
    mov ecx, 65001
    mov edx, 0x80
    mov r8, rsi
    mov r9, rdi
    mov [rsp+32], r14
    lea rax, [rdi+rdi*2+1]
    mov [rsp+40], rax
    mov [rsp+216], rax
    mov QWORD PTR [rsp+48], 0
    mov QWORD PTR [rsp+56], 0
    WIN WideCharToMultiByte
    test eax, eax
    jz .L\name\()_conversion_error
    # Defend output count before publishing or advancing arena.
    cmp rax, [rsp+216]
    jae .L\name\()_io_error
    jmp .L\name\()_store
.L\name\()_empty_token:
    xor eax, eax
.L\name\()_store:
    mov rcx, rbx
    shl rcx, 4
    mov [r13+rcx+16], r14
    mov [r13+rcx+24], rax
    lea rax, [r14+rax+1]
    mov [rsp+184], rax
    inc rbx
    jmp .L\name\()_token
.if !\env
.L\name\()_skip:
    add r12, 2
    jmp .L\name\()_token
.endif
.L\name\()_success:
.if \env
    mov rcx, [rsp+192]
    WIN FreeEnvironmentStringsW
    test eax, eax
    jz .L\name\()_fatal
    mov QWORD PTR [rsp+192], 0
.endif
    mov [r13], rbx
    mov [r15], r13
    mov rax, r13
    jmp .L\name\()_result
.L\name\()_conversion_error:
    WIN GetLastError
    cmp eax, 1113
    jne .L\name\()_io_error
    mov rax, -84
    jmp .L\name\()_failure
.L\name\()_source_error:
.if \env
    mov rax, -12
.else
    mov rax, -5
.endif
    jmp .L\name\()_failure
.L\name\()_too_large:
    mov rax, -7
    jmp .L\name\()_failure
.L\name\()_oom:
    mov rax, -12
    jmp .L\name\()_failure
.L\name\()_io_error:
    mov rax, -5
.L\name\()_failure:
    mov [rsp+200], rax
.if \env
    mov rcx, [rsp+192]
    test rcx, rcx
    jz .L\name\()_free_arena
    WIN FreeEnvironmentStringsW
    test eax, eax
    jz .L\name\()_fatal
.endif
.L\name\()_free_arena:
    test r13, r13
    jz .L\name\()_failed_clean
    mov rcx, r13
    xor edx, edx
    mov r8d, 0x8000
    WIN VirtualFree
    test eax, eax
    jz .L\name\()_fatal
.L\name\()_failed_clean:
    mov rax, [rsp+200]
    mov [r15], rax
.L\name\()_result:
    test rax, rax
.if \at
    js .L\name\()_empty
    mov rcx, [rsp+208]
    cmp rcx, [rax]
    jae .L\name\()_empty
    shl rcx, 4
    mov rdx, [rax+rcx+24]
    mov rax, [rax+rcx+16]
.else
    js .L\name\()_return
    mov rax, [rax]
.endif
    jmp .L\name\()_return
.L\name\()_empty:
    xor eax, eax
    xor edx, edx
.L\name\()_return:
    RETURN
.L\name\()_fatal:
    mov ecx, 103
    WIN ExitProcess
    ud2
.size \name, .-\name
.endm
CONTEXT __rt_host_arg_count, 0, 0
CONTEXT __rt_host_arg_at, 0, 1
CONTEXT __rt_host_env_count, 1, 0
CONTEXT __rt_host_env_at, 1, 1
.section .note.GNU-stack,"",@progbits
