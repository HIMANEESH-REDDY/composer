"""Trusted failure controls for direct-child CV01 supervision."""
import sys
import time

mode = sys.argv[1]
if mode == "stall":
    time.sleep(30)
elif mode == "stdout":
    sys.stdout.buffer.write(b"x" * (2 * 1024 * 1024 + 1))
    sys.stdout.buffer.flush()
    time.sleep(30)
elif mode == "stderr":
    sys.stderr.buffer.write(b"x" * (64 * 1024 + 1))
    sys.stderr.buffer.flush()
    time.sleep(30)
elif mode == "duplex":
    sys.stdout.buffer.write(b"x" * (256 * 1024))
    sys.stdout.buffer.flush()
    payload = sys.stdin.buffer.read(1024 * 1024 + 1)
    if len(payload) != 1024 * 1024:
        sys.exit(2)
else:
    sys.exit(2)
