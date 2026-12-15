.intel_syntax noprefix
.text
.global run
run:
 mov QWORD PTR [r10+8], 1
.pass:
 xor r11d,r11d
 xor ecx,ecx
.loop:
 cmp rcx,[r10]
 jae .pass_done
 lea r8,[r10+32]
 mov r9,rcx
 shl r9,5
 add r8,r9
 cmp QWORD PTR [r8],1
 jne .next
 cmp QWORD PTR [r8+16],0
 jl .next
 mov r11d,1
 inc QWORD PTR [r8+24]
 inc QWORD PTR [r10+24]
 mov rax,[r8+24]
 cmp rax,[r8+16]
 jb .next
 mov QWORD PTR [r8],3
.next:
 inc rcx
 jmp .loop
.pass_done:
 test r11,r11
 jne .pass
 mov QWORD PTR [r10+8],0
 mov rax,[r10]
 ret
