"""Install the multi-resolution app icon into a freshly built Windows PE."""
import ctypes as c
import struct
import sys
from pathlib import Path

api = c.WinDLL("kernel32", use_last_error=True)
begin = api.BeginUpdateResourceW
begin.argtypes = [c.c_wchar_p, c.c_int]
begin.restype = c.c_void_p
write = api.UpdateResourceW
write.argtypes = [c.c_void_p, c.c_void_p, c.c_void_p, c.c_ushort, c.c_char_p, c.c_uint]
finish = api.EndUpdateResourceW
finish.argtypes = [c.c_void_p, c.c_int]

ico = Path("assets/mark.ico").read_bytes()
count = struct.unpack_from("<H", ico, 4)[0]
group = ico[:6]
handle = begin(str(Path(sys.argv[1]).resolve()), False)
if not handle:
    raise c.WinError(c.get_last_error())
try:
    for index in range(count):
        pos = 6 + 16 * index
        length, offset = struct.unpack_from("<II", ico, pos + 8)
        group += ico[pos:pos + 12] + struct.pack("<H", index + 1)
        if not write(handle, 3, index + 1, 0, ico[offset:offset + length], length):
            raise c.WinError(c.get_last_error())
    if not write(handle, 14, 1, 0, group, len(group)):
        raise c.WinError(c.get_last_error())
except BaseException:
    finish(handle, True)
    raise
if not finish(handle, False):
    raise c.WinError(c.get_last_error())
