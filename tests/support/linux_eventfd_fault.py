"""Inject eventfd short I/O and EINTR; skipped calls have no kernel effects."""
import ctypes,errno,json,os,signal,sys
class Registers(ctypes.Structure):
    _fields_=[(n,ctypes.c_ulonglong) for n in ('r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]
libc=ctypes.CDLL(None,use_errno=True);libc.ptrace.restype=ctypes.c_long
def ptrace(req,pid,data=0):
    v=libc.ptrace(req,pid,None,data)
    if v == -1: raise OSError(ctypes.get_errno(),'ptrace')
    return v
report,exe=sys.argv[1:];pid=os.fork()
if pid==0:
    ptrace(0,0);os.kill(os.getpid(),signal.SIGSTOP);os.execv(exe,[exe])
counts={'read':0,'write':0};active=False;entering=True;syscall=-1;inject=None
try:
    _,status=os.waitpid(pid,0)
    if not os.WIFSTOPPED(status):raise RuntimeError('trace setup')
    ptrace(0x4200,pid,0x1|0x100000);ptrace(24,pid)
    while True:
        _,status=os.waitpid(pid,0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):break
        stopped=os.WSTOPSIG(status)
        if stopped == signal.SIGTRAP|0x80:
            r=Registers();ptrace(12,pid,ctypes.byref(r))
            if entering:
                syscall=r.orig_rax;inject=None
                if active and r.rdi>=3 and r.rdx==8 and syscall in (0,1):
                    name='read' if syscall==0 else 'write';counts[name]+=1
                    if name=='write' and counts[name]==1:inject=4
                    if name=='read' and counts[name]==1:inject=-errno.EINTR
                    if name=='read' and counts[name]==2:inject=4
                    if inject is not None:r.orig_rax=0xffffffffffffffff;ptrace(13,pid,ctypes.byref(r))
            else:
                if syscall==59 and ctypes.c_longlong(r.rax).value==0:active=True
                if inject is not None:r.rax=inject&0xffffffffffffffff;ptrace(13,pid,ctypes.byref(r))
            entering=not entering;ptrace(24,pid)
        else:ptrace(24,pid,0 if stopped==signal.SIGTRAP else stopped)
    code=os.waitstatus_to_exitcode(status)
    with open(report,'w',encoding='utf-8') as out:json.dump({'calls':counts,'exit':code},out)
    sys.exit(code if code>=0 else 128-code)
finally:
    try:os.kill(pid,signal.SIGKILL)
    except ProcessLookupError:pass
