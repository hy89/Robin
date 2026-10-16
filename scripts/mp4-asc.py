"""从 MP4 的 esds 里抠出 AudioSpecificConfig 并解出关键字段（调试 AAC 用）。

用法：python mp4-asc.py <文件>
"""
import struct
import sys

data = open(sys.argv[1], "rb").read()
at = data.find(b"esds")
if at < 0:
    print("没有找到 esds")
    raise SystemExit(1)
box = at + 4  # 跳过 atom 名
# 版本 + 标志
version_flags = data[box : box + 4]
print("version/flags:", version_flags.hex())
pos = box + 4
# ES_Descriptor
tag = data[pos]
size = 0
pos += 1
while True:
    byte = data[pos]
    pos += 1
    size = (size << 7) | (byte & 0x7F)
    if not byte & 0x80:
        break
print(f"ES_Descriptor tag=0x{tag:02x} size={size}")
es_id = struct.unpack(">H", data[pos : pos + 2])[0]
flags = data[pos + 2]
pos += 3
print(f"  es_id={es_id} flags=0x{flags:02x}")
if flags & 0x80:
    pos += 2
if flags & 0x40:
    url_len = data[pos]
    pos += 1 + url_len
if flags & 0x20:
    pos += 2

def read_len(p):
    total = 0
    while True:
        byte = data[p]
        p += 1
        total = (total << 7) | (byte & 0x7F)
        if not byte & 0x80:
            return total, p

tag = data[pos]
pos += 1
size, pos = read_len(pos)
print(f"  DecoderConfigDescriptor tag=0x{tag:02x} size={size}")
object_type = data[pos]
pos += 1
stream_type = data[pos]
pos += 1
buffer_size = struct.unpack(">I", b"\x00" + data[pos : pos + 3])[0]
pos += 3
max_bitrate = struct.unpack(">I", data[pos : pos + 4])[0]
pos += 4
avg_bitrate = struct.unpack(">I", data[pos : pos + 4])[0]
pos += 4
print(
    f"    object_type=0x{object_type:02x} stream_type=0x{stream_type:02x} "
    f"max={max_bitrate} avg={avg_bitrate}"
)

tag = data[pos]
pos += 1
size, pos = read_len(pos)
asc = data[pos : pos + size]
print(f"  DecoderSpecificInfo tag=0x{tag:02x} size={size} asc={asc.hex()}")

# 解析 AudioSpecificConfig（前若干 bit）
bits = "".join(f"{byte:08b}" for byte in asc)
aot = int(bits[0:5], 2)
freq_index = int(bits[5:9], 2)
RATES = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350]
rate = RATES[freq_index] if freq_index < len(RATES) else f"index {freq_index}"
channels = int(bits[9:13], 2)
print(f"    AudioObjectType={aot} (5=HE-AAC/SBR, 2=AAC-LC) sample_rate={rate} channels={channels}")

# mvhd 里的时长（用于校验解码结果是否对得上）
i = data.find(b"mvhd")
if i > 0:
    body = data[i + 4 :]
    if body[0] == 0:
        ts = struct.unpack(">I", body[12:16])[0]
        dur = struct.unpack(">I", body[16:20])[0]
    else:
        ts = struct.unpack(">I", body[20:24])[0]
        dur = struct.unpack(">Q", body[24:32])[0]
    print(f"mvhd: timescale={ts} duration={dur} => {dur / ts:.2f} 秒")

