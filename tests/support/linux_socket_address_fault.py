"""Inject test-only getsockname results; no real failure or signal is modeled."""
import ctypes, errno, json, os, signal, sys
class Registers(ctypes.Structure):
    _fields_ = [(n, ctypes.c_ulonglong) for n in ('r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]
libc=ctypes.CDLL(None,use_errno=True)
libc.ptrace.restype=ctypes.c_long
def trace(req,pid,addr=None,data=0):
    ctypes.set_errno(0); r=libc.ptrace(req,pid,addr,data)
    if r == -1 and ctypes.get_errno(): raise OSError(ctypes.get_errno(),'ptrace')
    return r
report,exe=sys.argv[1:];pid=os.fork()
if pid==0:
    trace(0,0);os.kill(os.getpid(),signal.SIGSTOP);os.execv(exe,[exe])
count=0;active=False;entering=True;inject=False;call=-1
try:
    os.waitpid(pid,0);trace(0x4200,pid,None,0x100001);trace(24,pid)
    while True:
        _,status=os.waitpid(pid,0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):break
        sig=os.WSTOPSIG(status)
        if sig==(signal.SIGTRAP|0x80):
            regs=Registers();trace(12,pid,None,ctypes.byref(regs))
            if entering:
                call=regs.orig_rax;inject=active and call==51
                if inject:
                    count+=1
                    assert count<=4 and regs.rdi==0
                    if count>1:
                        if count==2: payload=bytes.fromhex('0300')+bytes(30); size=16
                        elif count==3: payload=bytes.fromhex('0200')+bytes(30); size=15
                        else: payload=bytes.fromhex('0a00123400000000ff010db885a30000112233445566778878563412')+bytes(4); size=28
                        for off in (0,8,16,24):trace(5,pid,ctypes.c_void_p(regs.rsi+off),ctypes.c_void_p(int.from_bytes(payload[off:off+8],'little')))
                        trace(5,pid,ctypes.c_void_p(regs.rdx),ctypes.c_void_p(size))
                    regs.orig_rax=0xffffffffffffffff;trace(13,pid,None,ctypes.byref(regs))
            else:
                if call==59 and ctypes.c_longlong(regs.rax).value==0:active=True
                if inject:
                    regs.rax=(-errno.EINTR if count==1 else 0)&0xffffffffffffffff;trace(13,pid,None,ctypes.byref(regs))
            entering=not entering;trace(24,pid)
        else:trace(24,pid,None,0 if sig==signal.SIGTRAP else sig)
    code=os.waitstatus_to_exitcode(status)
    with open(report,'w',encoding='utf-8') as f:json.dump({'calls':count,'exit':code},f)
    sys.exit(code if code>=0 else 128-code)
finally:
    try:os.kill(pid,signal.SIGKILL)
    except ProcessLookupError:pass
