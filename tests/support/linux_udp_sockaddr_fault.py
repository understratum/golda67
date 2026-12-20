"""Inspect addressed sendto records and inject EINTR then EHOSTUNREACH."""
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
count=0;active=False;entering=True;inject=None;call=-1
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
                if active and call==44:
                    count+=1;assert count<=4 and regs.r10==0x4000 and regs.rdx==1
                    record=bytearray()
                    for off in range(0,32,8):record.extend((trace(2,pid,ctypes.c_void_p(regs.r8+off))&0xffffffffffffffff).to_bytes(8,'little'))
                    expected=(bytes.fromhex('02001234ef010203')+bytes(8)) if count<=2 else bytes.fromhex('0a00123400000000ff010db885a30000112233445566778878563412')
                    assert regs.r9==len(expected) and record[:len(expected)]==expected,(count,record.hex())
                    inject=-errno.EINTR if count in (1,3) else -errno.EHOSTUNREACH
                    regs.orig_rax=0xffffffffffffffff;trace(13,pid,None,ctypes.byref(regs))
            else:
                if call==59 and ctypes.c_longlong(regs.rax).value==0:active=True
                if inject is not None:regs.rax=inject&0xffffffffffffffff;trace(13,pid,None,ctypes.byref(regs))
            entering=not entering;trace(24,pid)
        else:trace(24,pid,None,0 if sig==signal.SIGTRAP else sig)
    code=os.waitstatus_to_exitcode(status)
    with open(report,'w',encoding='utf-8') as f:json.dump({'calls':count,'exit':code},f)
    sys.exit(code if code>=0 else 128-code)
finally:
    try:os.kill(pid,signal.SIGKILL)
    except ProcessLookupError:pass
