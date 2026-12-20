"""Test-only fcntl/socket option interception and argument checks."""
import ctypes,errno,json,os,signal,sys
class Registers(ctypes.Structure):
    _fields_=[(n,ctypes.c_ulonglong) for n in ('r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]
libc=ctypes.CDLL(None,use_errno=True);libc.ptrace.restype=ctypes.c_long
def trace(req,pid,addr=None,data=0):
    ctypes.set_errno(0);r=libc.ptrace(req,pid,addr,data)
    if r==-1 and ctypes.get_errno():raise OSError(ctypes.get_errno(),'ptrace')
    return r
report,exe=sys.argv[1:];pid=os.fork()
if pid==0:trace(0,0);os.kill(os.getpid(),signal.SIGSTOP);os.execv(exe,[exe])
counts={'fcntl':0,'setsockopt':0,'getsockopt':0};active=False;entering=True;inject=None;call=-1
try:
    os.waitpid(pid,0);trace(0x4200,pid,None,0x100001);trace(24,pid)
    while True:
        _,status=os.waitpid(pid,0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):break
        sig=os.WSTOPSIG(status)
        if sig==(signal.SIGTRAP|0x80):
            regs=Registers();trace(12,pid,None,ctypes.byref(regs))
            if entering:
                call=regs.orig_rax;inject=None
                name={72:'fcntl',54:'setsockopt',55:'getsockopt'}.get(call) if active else None
                if name:
                    counts[name]+=1;n=counts[name];assert regs.rdi==0
                    if name=='fcntl':
                        if n==1:assert regs.rsi==3;inject=-errno.EINTR
                        elif n==2:assert regs.rsi==3;inject=0x402
                        elif n==3:assert regs.rsi==4 and regs.rdx==0xc02;inject=-errno.EIO
                        else:raise AssertionError((name,n))
                    elif name=='setsockopt':
                        if n in (1,2):
                            assert regs.rsi==1 and regs.rdx==(20 if n==1 else 21) and regs.r8==16
                            sec=trace(2,pid,ctypes.c_void_p(regs.r10));usec=trace(2,pid,ctypes.c_void_p(regs.r10+8))
                            assert (sec,usec)==((0,0) if n==1 else (2147483,647000))
                        elif n==3:assert regs.rsi==0 and regs.rdx==35 and regs.r8==8
                        else:raise AssertionError((name,n))
                        inject=-errno.EINTR
                    else:assert regs.rsi==1 and regs.rdx==4;inject=-errno.EINTR
                    regs.orig_rax=0xffffffffffffffff;trace(13,pid,None,ctypes.byref(regs))
            else:
                if call==59 and ctypes.c_longlong(regs.rax).value==0:active=True
                if inject is not None:regs.rax=inject&0xffffffffffffffff;trace(13,pid,None,ctypes.byref(regs))
            entering=not entering;trace(24,pid)
        else:trace(24,pid,None,0 if sig==signal.SIGTRAP else sig)
    code=os.waitstatus_to_exitcode(status)
    with open(report,'w',encoding='utf-8') as f:json.dump({'calls':counts,'exit':code},f)
    sys.exit(code if code>=0 else 128-code)
finally:
    try:os.kill(pid,signal.SIGKILL)
    except ProcessLookupError:pass
