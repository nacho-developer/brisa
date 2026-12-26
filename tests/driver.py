"""Conduce una Brisa compilada con `--features selftest` por stdin."""
import os, struct, subprocess, time, zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = f"{ROOT}/target/selftest/release/brisa"

class Brisa:
    def __init__(self, out, **env):
        self.out, self.fails = out, 0
        self.start(**env)

    def start(self, **env):
        self.app = subprocess.Popen([BIN], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                                    bufsize=1, cwd="/", env={**os.environ, **env})

    def send(self, cmd, wait=0.15):
        try:
            self.app.stdin.write(cmd + "\n")
        except BrokenPipeError:
            pass  # La app ya ha salido.
        time.sleep(wait)

    def state(self):
        self.send("state", 0)
        return self.app.stdout.readline().strip()

    def check(self, ok, what, detail=""):
        self.fails += not ok
        print("ok   " if ok else "FALLO", what, "" if ok else detail)

    def expect(self, text, what, timeout=6):
        end = time.time() + timeout
        while text not in (s := self.state()) and time.time() < end:
            time.sleep(0.1)
        self.check(text in s, what, f"\n      esperado {text!r} en {s}")

    def shot(self, name):
        raw = f"{self.out}/{name}.raw"
        self.send(f"shot {raw}", 0)
        self.app.stdout.readline()
        data = open(raw, "rb").read()
        os.remove(raw)
        head, px = data.split(b"\n", 1)
        w, h = map(int, head.split())
        rgb = bytearray(w * h * 3)
        rgb[0::3], rgb[1::3], rgb[2::3] = px[2::4], px[1::4], px[0::4]
        rows = b"".join(b"\0" + rgb[y * w * 3:(y + 1) * w * 3] for y in range(h))
        chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
        with open(f"{self.out}/{name}.png", "wb") as f:
            f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                    + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))
