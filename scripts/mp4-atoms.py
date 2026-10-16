"""打印文件前 N 字节里所有看起来像 MP4 atom 名的 4 字节串（调试容器用）。"""
import re
import sys

path = sys.argv[1]
limit = int(sys.argv[2]) if len(sys.argv) > 2 else 900
data = open(path, "rb").read(limit)
for match in re.finditer(rb"[a-zA-Z0-9]{4}", data):
    print(match.start(), match.group().decode())
