"""Inject EINTR into selected memfd calls without executing them (x86-64)."""
import ctypes, errno, json, os, signal, sys
class Registers(ctypes.Structure):
    _fields_ = [(n, ctypes.c_ulonglong) for n in ('r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]
libc=ctypes.CDLL(None,use_errno=True)
libc.ptrace.restype=ctypes.c_long
def ptrace(request,pid,data=0):
    result=libc.ptrace(request,pid,None,data)
    if result == -1: raise OSError(ctypes.get_errno(),'ptrace')
    return result
report,exe=sys.argv[1:]
pid=os.fork()
if pid==0:
    ptrace(0,0); os.kill(os.getpid(),signal.SIGSTOP); os.execv(exe,[exe])
counts={n:0 for n in ('create','get','add','read','write','close')}
injected={n:0 for n in counts}
active=False; entering=True; syscall=-1; inject=False
try:
    _,status=os.waitpid(pid,0)
    if not os.WIFSTOPPED(status): raise RuntimeError('trace setup')
    ptrace(0x4200,pid,0x1|0x100000);ptrace(24,pid)
    while True:
        _,status=os.waitpid(pid,0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status): break
        stopped=os.WSTOPSIG(status)
        if stopped == signal.SIGTRAP|0x80:
            r=Registers();ptrace(12,pid,ctypes.byref(r))
            if entering:
                syscall=r.orig_rax;inject=False
                name=None
                if active:
                    if syscall==319: name='create'
                    elif syscall==72 and r.rsi==1034: name='get'
                    elif syscall==72 and r.rsi==1033: name='add'
                    elif syscall==0 and r.rdi>=3: name='read'
                    elif syscall==1 and r.rdi>=3: name='write'
                    elif syscall==3 and r.rdi>=3: name='close'
                if name:
                    counts[name]+=1
                    if counts[name]==1:
                        inject=True;injected[name]+=1;r.orig_rax=0xffffffffffffffff;ptrace(13,pid,ctypes.byref(r))
            else:
                if syscall==59 and ctypes.c_longlong(r.rax).value==0: active=True
                if inject: r.rax=(-errno.EINTR)&0xffffffffffffffff;ptrace(13,pid,ctypes.byref(r))
            entering=not entering;ptrace(24,pid)
        else: ptrace(24,pid,0 if stopped==signal.SIGTRAP else stopped)
    code=os.waitstatus_to_exitcode(status)
    with open(report,'w',encoding='utf-8') as out: json.dump({'calls':counts,'injected':injected,'exit':code},out)
    sys.exit(code if code>=0 else 128-code)
finally:
    try: os.kill(pid,signal.SIGKILL)
    except ProcessLookupError: pass
