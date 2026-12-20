"""Run a native test with a small FD limit so descriptor leaks are observable."""
import os
import resource
import sys
resource.setrlimit(resource.RLIMIT_NOFILE, (32, 32))
os.execv(sys.argv[1], sys.argv[1:])
