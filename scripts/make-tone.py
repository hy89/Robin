import math, struct, sys, wave

path = sys.argv[1]
seconds = float(sys.argv[2]) if len(sys.argv) > 2 else 12.0
freq = float(sys.argv[3]) if len(sys.argv) > 3 else 440.0
silence = float(sys.argv[4]) if len(sys.argv) > 4 else 0.0
tail = float(sys.argv[5]) if len(sys.argv) > 5 else 0.0
rate = 48000
amplitude = 0.5

lead = int(silence * rate)
frames = int(seconds * rate)
trail = int(tail * rate)
with wave.open(path, "wb") as w:
    w.setnchannels(1)
    w.setsampwidth(2)
    w.setframerate(rate)
    data = bytearray()
    data += b"\x00\x00" * lead
    for n in range(frames):
        # 加 20ms 淡入淡出，避免起止爆音
        env = min(1.0, n / (0.02 * rate), (frames - n) / (0.02 * rate))
        value = int(amplitude * env * 32767 * math.sin(2 * math.pi * freq * n / rate))
        data += struct.pack("<h", value)
    data += b"\x00\x00" * trail
    w.writeframes(bytes(data))
total = (lead + frames + trail) / rate
print(f"wrote {path}: {silence}s silence + {seconds}s {freq}Hz + {tail}s silence = {total}s, {lead + frames + trail} frames")
