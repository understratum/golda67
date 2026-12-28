"""Trace specific FD calls, inject one pre-kernel EINTR, and observe atomic flags."""
import ctypes, errno, json, os, signal, sys
class Registers(ctypes.Structure):
    _fields_=[(n,ctypes.c_ulonglong) for n in ('r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]
libc=ctypes.CDLL(None,use_errno=True); libc.ptrace.restype=ctypes.c_long
def ptrace(req,pid,data=0):
    v=libc.ptrace(req,pid,None,data)
    if v == -1: raise OSError(ctypes.get_errno(),'ptrace')
    return v
report,exe=sys.argv[1:]; pid=os.fork()
if pid==0:
    ptrace(0,0);os.kill(os.getpid(),signal.SIGSTOP);os.execv(exe,[exe])
counts={n:0 for n in ('pipe','dup','dup3','fsync','fdatasync','pread','pwrite','readv','writev')}; flags={}; active=False; entering=True; nr=-1; inject=False
try:
    _,status=os.waitpid(pid,0)
    if not os.WIFSTOPPED(status): raise RuntimeError('trace setup')
    ptrace(0x4200,pid,0x1|0x100000); ptrace(24,pid)
    while True:
        _,status=os.waitpid(pid,0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status): break
        stopped=os.WSTOPSIG(status)
        if stopped == signal.SIGTRAP|0x80:
            r=Registers();ptrace(12,pid,ctypes.byref(r))
            if entering:
                nr=r.orig_rax; inject=False
                name={293:'pipe',292:'dup3',74:'fsync',75:'fdatasync',17:'pread',18:'pwrite',19:'readv',20:'writev'}.get(nr)
                if nr==72 and r.rsi==1030: name='dup'
                if active and name:
                    counts[name]+=1
                    if name=='pipe': flags.setdefault('pipe',r.rsi)
                    if name=='dup3': flags.setdefault('dup3',r.rdx)
                    if name=='dup': flags.setdefault('dup_command',r.rsi)
                    if counts[name]==1:
                        inject=True;r.orig_rax=0xffffffffffffffff;ptrace(13,pid,ctypes.byref(r))
            else:
                if nr==59 and ctypes.c_longlong(r.rax).value==0: active=True
                if inject:r.rax=(-errno.EINTR)&0xffffffffffffffff;ptrace(13,pid,ctypes.byref(r))
            entering=not entering;ptrace(24,pid)
        else:ptrace(24,pid,0 if stopped==signal.SIGTRAP else stopped)
    code=os.waitstatus_to_exitcode(status)
    with open(report,'w',encoding='utf8') as f: json.dump({'counts':counts,'flags':flags,'exit':code},f,sort_keys=True)
    sys.exit(code if code>=0 else 128-code)
finally:
    try:os.kill(pid,signal.SIGKILL)
    except ProcessLookupError:pass
