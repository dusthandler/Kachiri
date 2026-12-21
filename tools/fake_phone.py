#!/usr/bin/env python3
"""Un Android de mentira para probar la sincronización en Linux sin móvil.

Se presenta al kernel como un dispositivo USB (con vhci_hcd, el mismo módulo que usa USB/IP) y habla
MTP como el servidor de Android, sobre una carpeta normal. Hace falta ser root:

    modprobe vhci-hcd
    python3 tools/fake_phone.py /tmp/movil              # en "Transferencia de archivos"
    python3 tools/fake_phone.py /tmp/movil --locked     # bloqueado (se desbloquea con SIGUSR1)
    python3 tools/fake_phone.py /tmp/movil --ptp        # en modo fotos

Se desconecta al cerrarlo (Ctrl+C) o con SIGTERM.
"""
import argparse, os, shutil, signal, socket, struct, sys, threading, time

ap = argparse.ArgumentParser()
ap.add_argument("folder")
ap.add_argument("--locked", action="store_true")
ap.add_argument("--ptp", action="store_true")
ap.add_argument("--name", default="Pixel de prueba")
ap.add_argument("--no-zlp", action="store_true", help="no enviar paquete vacío tras datos que acaban justos")
ap.add_argument("--session-open", action="store_true", help="como si otro programa hubiera dejado la sesión abierta")
ap.add_argument("--stale", action="store_true", help="con datos a medias de otro programa")
ap.add_argument("--unplug-after", type=int, default=0, help="desenchufarse al recibir esta cantidad de bytes")
ap.add_argument("--log", action="store_true")
args = ap.parse_args()
root = os.path.abspath(args.folder)
PKT = 512
ASSOC = 0x3001


def log(*a):
    if args.log:
        print(*a, file=sys.stderr, flush=True)


# ------------------------------------------------------------------ descriptores USB
STR = ["", "Google", args.name, "FAKE0001", "MTP" if not args.ptp else ""]
DEV = struct.pack("<BBHBBBBHHHBBBB", 18, 1, 0x200, 0, 0, 0, 64, 0x18D1, 0x4EE1, 0x440, 1, 2, 3, 1)
CONF = (
    struct.pack("<BBBBBBBBB", 9, 4, 0, 0, 3, 6, 1, 1, 4 if not args.ptp else 0)
    + struct.pack("<BBBBHB", 7, 5, 0x81, 2, PKT, 0)
    + struct.pack("<BBBBHB", 7, 5, 0x01, 2, PKT, 0)
    + struct.pack("<BBBBHB", 7, 5, 0x82, 3, 28, 6)
)
CONF = struct.pack("<BBHBBBBB", 9, 2, 9 + len(CONF), 1, 1, 0, 0x80, 250) + CONF
QUAL = struct.pack("<BBHBBBBBB", 10, 6, 0x200, 0, 0, 0, 64, 1, 0)


def control(setup):
    kind, req, val, idx, ln = struct.unpack("<BBHHH", setup)
    if kind == 0x80 and req == 6:
        t, i = val >> 8, val & 0xFF
        d = {1: DEV, 2: CONF, 6: QUAL}.get(t)
        if t == 3:
            s = b"\x09\x04" if i == 0 else STR[i].encode("utf-16le") if i < len(STR) else None
            d = None if s is None else bytes([len(s) + 2, 3]) + s
        return d[:ln] if d is not None else None
    if kind == 0x80 and req == 0:
        return b"\0\0"
    if kind == 0x80 and req == 8:
        return b"\1"
    if kind == 0xA1 and req == 0x67:
        return struct.pack("<HH", 4, 0x2001)
    if kind == 0x21 and req in (0x64, 0x66):
        log("control: reset")
        phone.reset()
        return b""
    if kind & 0x80 == 0:
        return b""
    return None


# ------------------------------------------------------------------ servidor MTP (como el de Android)
class Phone:
    def __init__(self):
        self.queue = []  # bloques pendientes de enviar al PC: (tipo, bytes)
        self.rx = bytearray()
        self.need = None  # (op, tid, params, total) mientras llegan datos
        self.sink = None
        self.session = args.session_open
        self.unlocked = not args.locked
        self.ids = {}
        self.paths = {}
        self.next = 1
        self.pending = None
        self.received = 0
        if args.stale:
            self.queue.append((2, struct.pack("<IHHI", 5000, 2, 0x1009, 7) + b"x" * 1000))

    def reset(self):
        self.queue.clear()
        self.rx.clear()
        self.need = None

    def id_of(self, path):
        if path not in self.paths:
            self.paths[path] = self.next
            self.ids[self.next] = path
            self.next += 1
        return self.paths[path]

    # --- envío
    def push(self, kind, code, tid, payload=b""):
        self.queue.append((kind, struct.pack("<IHHI", 12 + len(payload), kind, code, tid) + payload))

    def reply(self, tid, code=0x2001, *params):
        self.push(3, code, tid, b"".join(struct.pack("<I", p) for p in params))

    def read_in(self, n):
        """Lo que da el móvil a una lectura de hasta n bytes. None: todavía nada."""
        if not self.queue:
            return None
        kind, b = self.queue.pop(0)
        part, rest = b[:n], b[n:]
        if rest:
            self.queue.insert(0, (kind, rest))
        elif kind == 2 and part and len(part) == n and n % PKT == 0 and not args.no_zlp:
            # Los datos acaban justo al borde de un paquete: detrás va uno vacío, en otra lectura.
            self.queue.insert(0, (3, b""))
        return part

    # --- recepción
    def write_out(self, data):
        self.received += len(data)
        if args.unplug_after and self.received > args.unplug_after:
            log("desenchufado")
            os._exit(0)
        if self.need is None:
            if len(data) == 0:
                return  # paquete vacío
            ln, kind, code, tid = struct.unpack_from("<IHHI", data)
            assert kind == 1, f"esperaba un comando y llega {kind}"
            params = struct.unpack_from(f"<{(ln - 12) // 4}I", data, 12)
            log(f"op 0x{code:04X}", [hex(p) for p in params])
            if code in (0x100C, 0x100D):
                self.need = [code, tid, params, None]
                self.rx.clear()
            else:
                self.command(code, tid, params)
            return
        if self.need[3] is None:
            ln, kind, code, tid = struct.unpack_from("<IHHI", data)
            assert kind == 2 and code == self.need[0] and tid == self.need[1], "cabecera de datos mala"
            self.need[3] = ln - 12
            data = data[12:]
            self.got = 0
            if code == 0x100D:
                self.sink = open(self.pending[0], "wb") if self.pending else None
        self.got += len(data)
        if self.need[0] == 0x100D:
            if self.sink:
                self.sink.write(data)
        else:
            self.rx += data
        assert self.got <= self.need[3], "más datos de los anunciados"
        if self.got == self.need[3]:
            code, tid, params, _ = self.need
            self.need = None
            self.data_done(code, tid, params)

    def string(self, b, at):
        n = b[at]
        return b[at + 1 : at + 1 + 2 * n].decode("utf-16le").rstrip("\0"), at + 1 + 2 * n

    def data_done(self, code, tid, params):
        if code == 0x100C:
            b = bytes(self.rx)
            fmt = struct.unpack_from("<H", b, 4)[0]
            size = struct.unpack_from("<I", b, 8)[0]
            name, at = self.string(b, 52)
            _, at = self.string(b, at)
            date, at = self.string(b, at)
            parent = root if params[1] in (0, 0xFFFFFFFF) else self.ids.get(params[1])
            if parent is None:
                return self.reply(tid, 0x201A)
            path = os.path.join(parent, name)
            have = {f.lower() for f in os.listdir(parent)}
            if name.lower() in have or "/" in name:
                return self.reply(tid, 0x2002)  # Android no sustituye
            if fmt == ASSOC:
                os.mkdir(path)
                return self.reply(tid, 0x2001, 0x10001, params[1], self.id_of(path))
            if size > shutil.disk_usage(root).free:
                return self.reply(tid, 0x200C)
            t = time.mktime(time.strptime(date[:15], "%Y%m%dT%H%M%S")) if date else time.time()
            self.pending = (path, size, t)
            return self.reply(tid, 0x2001, 0x10001, params[1], self.id_of(path))
        if self.sink is None:
            return self.reply(tid, 0x2015)
        self.sink.close()
        path, size, t = self.pending
        self.pending = None
        os.utime(path, (t, t))
        self.reply(tid, 0x2001 if os.path.getsize(path) == size else 0x2007)

    def command(self, code, tid, p):
        if code == 0x1002:
            if self.session:
                return self.reply(tid, 0x201E, 1)
            self.session = True
            return self.reply(tid)
        if not self.session:
            return self.reply(tid, 0x2003)
        if code == 0x1003:
            self.session = False
            return self.reply(tid)
        if code == 0x1004:
            return self.data(code, tid, struct.pack("<II", 1, 0x10001) if self.unlocked else struct.pack("<I", 0))
        if code == 0x1005:
            u = shutil.disk_usage(root)
            return self.data(code, tid, struct.pack("<HHHQQIBB", 3, 2, 0, u.total, u.free, 0x40000000, 0, 0))
        if code == 0x1007:
            d = root if p[2] in (0, 0xFFFFFFFF) else self.ids.get(p[2])
            if d is None or not os.path.isdir(d):
                return self.reply(tid, 0x2009)
            names = sorted(os.listdir(d))
            if args.ptp and d == root:
                names = [n for n in names if n in ("DCIM", "Pictures")]
            ids = [self.id_of(os.path.join(d, n)) for n in names]
            return self.data(code, tid, struct.pack(f"<I{len(ids)}I", len(ids), *ids))
        path = self.ids.get(p[0]) if p else None
        if path is None or not os.path.exists(path):
            return self.reply(tid, 0x2009)
        if code == 0x1008:
            st = os.stat(path)
            isdir = os.path.isdir(path)
            s = lambda x: (bytes([len(x.encode("utf-16le")) // 2 + 1]) + x.encode("utf-16le") + b"\0\0") if x else b"\0"
            b = struct.pack("<IHHI", 0x10001, ASSOC if isdir else 0x3000, 0, 0 if isdir else st.st_size)
            b += b"\0" * 26 + struct.pack("<IHII", 0, 1 if isdir else 0, 0, 0)
            b += s(os.path.basename(path)) + s("") + s(time.strftime("%Y%m%dT%H%M%S", time.localtime(st.st_mtime))) + s("")
            return self.data(code, tid, b)
        if code == 0x1009:
            with open(path, "rb") as f:
                return self.data(code, tid, f.read())
        if code == 0x100B:
            shutil.rmtree(path) if os.path.isdir(path) else os.remove(path)
            del self.ids[p[0]], self.paths[path]
            return self.reply(tid)
        self.reply(tid, 0x2005)

    def data(self, code, tid, payload):
        self.push(2, code, tid, payload)
        self.reply(tid)


phone = Phone()

# ------------------------------------------------------------------ USB/IP
srv = socket.socket()
srv.bind(("127.0.0.1", 0))
srv.listen(1)
kernel = socket.create_connection(srv.getsockname())
conn, _ = srv.accept()
conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
VHCI = "/sys/devices/platform/vhci_hcd.0"
port = None
for line in open(f"{VHCI}/status").read().splitlines()[1:]:
    hub, num, sta = line.split()[:3]
    if hub == "hs" and sta == "004":
        port = int(num)
        break
if port is None:
    sys.exit("no quedan puertos en vhci")
with open(f"{VHCI}/attach", "w") as f:
    f.write(f"{port} {kernel.fileno()} {0x10002} 3")
print(f"conectado en el puerto {port}", flush=True)


def detach(*_):
    try:
        with open(f"{VHCI}/detach", "w") as f:
            f.write(str(port))
    except OSError:
        pass
    os._exit(0)


def unlock(*_):
    phone.unlocked = True
    print("desbloqueado", flush=True)


signal.signal(signal.SIGTERM, detach)
signal.signal(signal.SIGINT, detach)
signal.signal(signal.SIGUSR1, unlock)


def recv(n):
    b = bytearray()
    while len(b) < n:
        c = conn.recv(n - len(b))
        if not c:
            os._exit(0)
        b += c
    return bytes(b)


waiting = []  # lecturas del PC sin respuesta todavía: (seq, n)


def ret(seq, status, actual, data=b""):
    conn.sendall(struct.pack(">IIIII", 3, seq, 0, 0, 0) + struct.pack(">iIIII", status, actual, 0, 0, 0) + b"\0" * 8 + data)


def serve():
    while waiting:
        seq, n = waiting[0]
        part = phone.read_in(n)
        if part is None:
            return
        waiting.pop(0)
        ret(seq, 0, len(part), part)


def loop():
    while True:
        h = recv(48)
        cmd, seq, devid, direction, ep = struct.unpack(">IIIII", h[:20])
        if cmd == 1:
            flags, n = struct.unpack(">Ii", h[20:28])
            data = recv(n) if direction == 0 and n else b""
            if ep == 0:
                r = control(h[40:48])
                if r is None:
                    ret(seq, -32, 0)
                elif direction == 1:
                    ret(seq, 0, len(r), r)
                else:
                    ret(seq, 0, n)
            elif ep == 1 and direction == 0:
                phone.write_out(data)
                ret(seq, 0, n)
            elif ep == 1:
                waiting.append((seq, n))
            # las del canal de avisos (ep 2) se quedan esperando
            serve()
        elif cmd == 2:
            victim = struct.unpack(">I", h[20:24])[0]
            had = [w for w in waiting if w[0] == victim]
            for w in had:
                waiting.remove(w)
            conn.sendall(struct.pack(">IIIII", 4, seq, 0, 0, 0) + struct.pack(">i", -104 if had else 0) + b"\0" * 24)


# El kernel usa el otro extremo; este proceso no debe cerrarlo mientras viva.
threading.Thread(target=loop, daemon=True).start()
while True:
    signal.pause()
