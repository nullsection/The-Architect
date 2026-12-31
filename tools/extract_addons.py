"""Carve Claude Code's embedded audio addons out of claude.exe (read-only).

Usage: python tools/extract_addons.py <output folder> [claude.exe]
Standard library only. Prints each addon's file offset, size and SHA-256.
"""
import hashlib, mmap, os, struct, sys

WANTED = {b"audio_capture_napi.dll": "audio-capture.node", b"voice_call_napi.dll": "voice-call.node"}
LIMIT = 16 << 20  # an addon is far smaller; the host executable is not

out = sys.argv[1]
exe = sys.argv[2] if len(sys.argv) > 2 else os.path.expanduser(r"~\.local\bin\claude.exe")
os.makedirs(out, exist_ok=True)
found = 0
with open(exe, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
    at = 0  # skip offset 0, which is claude.exe itself
    while (at := m.find(b"MZ", at + 1)) >= 0:
        if at + 64 > len(m):
            break
        pe = struct.unpack_from("<I", m, at + 0x3C)[0]          # e_lfanew
        if pe > 4096 or m[at + pe:at + pe + 4] != b"PE\0\0":
            continue
        sections, optional = struct.unpack_from("<H12xH", m, at + pe + 6)
        table = at + pe + 24 + optional
        # A PE file ends with its last section: SizeOfRawData + PointerToRawData.
        size = max(sum(struct.unpack_from("<II", m, table + 40 * i + 16)) for i in range(sections))
        if size > LIMIT:
            continue
        image = m[at:at + size]
        for marker, name in WANTED.items():
            if marker in image:
                with open(os.path.join(out, name), "wb") as o:
                    o.write(image)
                print(f"{name}  offset {at}  size {size}  sha256 {hashlib.sha256(image).hexdigest()}")
                found += 1
sys.exit(0 if found == len(WANTED) else f"expected {len(WANTED)} addons, found {found}")
