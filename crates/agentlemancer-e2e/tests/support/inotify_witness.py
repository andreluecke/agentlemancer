"""The read witness's kernel half (tests/support/read_witness.rs): reports every open and read of a file in the watched
directories, whoever makes it, one line each: `open <hex path>` or `read <hex path>`; `overflow -` when the kernel's queue
overflowed (the witness then knows it missed events). Prints `ready` once every watch is in. Exits when its stdin closes.

Standard library only (ctypes over libc's inotify): the e2e crate takes no dependency for it and the workspace forbids
`unsafe`. Events of one inotify instance arrive in the order the kernel queued them, which the witness's sentinel relies on.
"""

import ctypes
import os
import select
import struct
import sys

IN_ACCESS = 0x00000001
IN_OPEN = 0x00000020
IN_Q_OVERFLOW = 0x00004000

libc = ctypes.CDLL(None, use_errno=True)
fd = libc.inotify_init1(os.O_CLOEXEC)
if fd < 0:
    print("error inotify_init1 " + os.strerror(ctypes.get_errno()), flush=True)
    sys.exit(2)

watched = {}
for directory in sys.argv[1:]:
    raw = os.fsencode(directory)
    wd = libc.inotify_add_watch(fd, raw, IN_ACCESS | IN_OPEN)
    if wd < 0:
        print("error add_watch " + os.strerror(ctypes.get_errno()) + " " + raw.hex(), flush=True)
        sys.exit(2)
    watched[wd] = raw
print("ready", flush=True)

stdin = sys.stdin.fileno()
while True:
    ready, _, _ = select.select([fd, stdin], [], [])
    if stdin in ready and not os.read(stdin, 4096):
        break
    if fd not in ready:
        continue
    buffer = os.read(fd, 65536)
    at = 0
    while at < len(buffer):
        wd, mask, _cookie, length = struct.unpack_from("iIII", buffer, at)
        name = buffer[at + 16 : at + 16 + length].rstrip(b"\0")
        at += 16 + length
        if mask & IN_Q_OVERFLOW:
            print("overflow -", flush=True)
        elif wd in watched and name:
            kind = "open" if mask & IN_OPEN else "read" if mask & IN_ACCESS else None
            if kind:
                print(kind + " " + (watched[wd] + b"/" + name).hex(), flush=True)
