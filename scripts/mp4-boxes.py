"""列出 MP4 顶层 box（调试音频容器用）。用法：python mp4-boxes.py <文件> [最多输出字节]"""
import struct
import sys

path = sys.argv[1]
limit = int(sys.argv[2]) if len(sys.argv) > 2 else 200000
size = __import__("os").path.getsize(path)
with open(path, "rb") as handle:
    pos = 0
    while pos + 8 <= size and pos <= limit:
        handle.seek(pos)
        header = handle.read(8)
        length = struct.unpack(">I", header[:4])[0]
        kind = header[4:8].decode("latin1")
        print(pos, length, kind)
        if length == 0:
            break
        if length == 1:
            length = struct.unpack(">Q", handle.read(8))[0]
        if length < 8:
            print("bad box length")
            break
        pos += length
