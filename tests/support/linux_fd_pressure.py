"""Exec a test with exactly one free descriptor below a low RLIMIT_NOFILE."""
import errno, os, resource, sys
resource.setrlimit(resource.RLIMIT_NOFILE, (32, 32))
fds=[]
while True:
    try:
        fd=os.open('/dev/null', os.O_RDONLY)
        os.set_inheritable(fd,True)
        fds.append(fd)
    except OSError as error:
        if error.errno != errno.EMFILE: raise
        break
if not fds: raise RuntimeError('no descriptors available to reserve')
os.close(fds.pop())
os.execv(sys.argv[1],sys.argv[1:])
