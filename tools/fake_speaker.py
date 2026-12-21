#!/usr/bin/env python3
"""Altavoz de mentira con Google Cast, para probar la emisión de Kachiri sin tener uno delante.

Se anuncia en la red como uno de verdad (mDNS), acepta la conexión cifrada, arranca el reproductor,
se descarga la canción que le dan (y la guarda) y lleva la cuenta del tiempo.

    python tools/fake_speaker.py --dir CARPETA [--name Salón] [--ip 192.168.0.10] [--speed 10]

Con otro programa se le puede mandar por el puerto de control (TCP en 127.0.0.1, una orden por
línea): pause, play, volume 0.3, mute, close (cierra el reproductor), takeover (otra app pone lo
suyo), die (se apaga de golpe), status.
"""
import argparse, json, os, socket, ssl, struct, subprocess, sys, threading, time, urllib.request, urllib.error

p = argparse.ArgumentParser()
p.add_argument("--dir", required=True)
p.add_argument("--name", default="Salón de prueba")
p.add_argument("--model", default="Google Home Mini")
p.add_argument("--id", default="0123456789abcdef")
p.add_argument("--ip", default="127.0.0.1")
p.add_argument("--port", type=int, default=8009)
p.add_argument("--control", type=int, default=8010)
p.add_argument("--speed", type=float, default=1.0, help="el tiempo pasa N veces más deprisa")
p.add_argument("--launch-delay", type=float, default=0.3)
p.add_argument("--deaf", action="store_true", help="no llega a pedir la canción (cortafuegos)")
p.add_argument("--reject", action="store_true", help="no puede con ninguna canción")
p.add_argument("--no-mdns", action="store_true")
a = p.parse_args()
os.makedirs(a.dir, exist_ok=True)
T0 = time.time()
LOCK = threading.RLock()


def log(*x):
    print(f"{time.time() - T0:7.2f}", *x, flush=True)


# ------------------------------------------------------------------ mensajes
def varint(n):
    out = b""
    while n > 127:
        out += bytes([n & 127 | 128])
        n >>= 7
    return out + bytes([n])


def pack(src, dst, ns, body):
    m = b"\x08\x00"
    for tag, s in ((0x12, src), (0x1A, dst), (0x22, ns)):
        s = s.encode()
        m += bytes([tag]) + varint(len(s)) + s
    s = json.dumps(body).encode()
    m += b"\x28\x00\x32" + varint(len(s)) + s
    return struct.pack(">I", len(m)) + m


def unpack(m):
    f, i = {}, 0
    def rv():
        nonlocal i
        n = sh = 0
        while True:
            b = m[i]; i += 1
            n |= (b & 127) << sh; sh += 7
            if b < 128:
                return n
    while i < len(m):
        k = rv()
        if k & 7 == 0:
            f[k >> 3] = rv()
        else:
            n = rv(); f[k >> 3] = m[i:i + n]; i += n
    return f[2].decode(), f[3].decode(), f[4].decode(), json.loads(f[6].decode())


NS = "urn:x-cast:com.google.cast."


class Speaker:
    def __init__(self):
        self.clients = []
        self.volume, self.muted = 0.4, False
        self.app = None
        self.media = None
        self.session = 0
        self.subscribed = set()

    # estado
    def pos(self):
        m = self.media
        if not m:
            return 0
        return m["pos"] + ((time.time() - m["at"]) * a.speed if m["state"] == "PLAYING" else 0)

    def receiver_status(self, rid=0):
        st = {"volume": {"controlType": "attenuation", "level": self.volume, "muted": self.muted, "stepInterval": 0.05}}
        if self.app:
            st["applications"] = [self.app]
        return {"type": "RECEIVER_STATUS", "requestId": rid, "status": st}

    def media_status(self, rid=0, full=True, **extra):
        m = self.media
        if not m:
            return {"type": "MEDIA_STATUS", "requestId": rid, "status": []}
        s = {"mediaSessionId": m["id"], "playbackRate": 1, "playerState": m["state"], "currentTime": self.pos(),
             "supportedMediaCommands": 12303, "volume": {"level": 1, "muted": False}}
        if full:
            s["media"] = m["media"]
        s.update(extra)
        return {"type": "MEDIA_STATUS", "requestId": rid, "status": [s]}

    def all(self, src, ns, body):
        for c in list(self.clients):
            c.send(src, "*", ns, body)

    def tell_receiver(self, rid=0):
        self.all("receiver-0", NS + "receiver", self.receiver_status(rid))

    def tell_media(self, rid=0, **kw):
        if self.app:
            self.all(self.app["transportId"], NS + "media", self.media_status(rid, **kw))

    def state(self, st, rid=0):
        m = self.media
        if m:
            m["pos"], m["at"], m["state"] = self.pos(), time.time(), st
            log("estado", st, f"{m['pos']:.1f} s")
        self.tell_media(rid, full=False)

    def launch(self, app, rid):
        time.sleep(a.launch_delay)
        with LOCK:
            if not self.app or self.app["appId"] != app:
                self.app = {"appId": app, "displayName": "Default Media Receiver", "sessionId": f"s-{time.time():.0f}",
                            "transportId": f"web-{time.time():.0f}", "isIdleScreen": False, "namespaces": [{"name": NS + "media"}]}
            log("app en marcha")
            self.tell_receiver(rid)

    def close_app(self):
        if self.app:
            t = self.app["transportId"]
            self.app, self.media = None, None
            log("app cerrada")
            self.tell_receiver()
            self.all(t, NS + "tp.connection", {"type": "CLOSE"})

    def load(self, body, rid):
        with LOCK:
            if self.media and self.media["state"] != "IDLE":
                self.media["state"] = "IDLE"
                self.tell_media(0, full=False, idleReason="INTERRUPTED")
            self.session += 1
            sid = self.session
            url = body["media"]["contentId"]
            self.media = None
        log("cargar", body["media"]["contentType"], json.dumps(body["media"]["metadata"], ensure_ascii=False)[:200], "desde", body.get("currentTime"))
        def fail():
            with LOCK:
                self.media = {"id": sid, "state": "IDLE", "pos": 0, "at": 0, "media": body["media"]}
                self.tell_media(0, idleReason="ERROR")
                self.media = None
                self.all(self.app["transportId"], NS + "media", {"type": "LOAD_FAILED", "requestId": rid})
        if a.deaf:
            time.sleep(1); return fail()
        try:
            img = body["media"]["metadata"].get("images")
            if img:
                r = urllib.request.urlopen(img[0]["url"], timeout=5)
                data = r.read(); log("carátula", r.headers["Content-Type"], len(data), "bytes")
            t = time.time()
            r = urllib.request.urlopen(urllib.request.Request(url, headers={"Range": "bytes=0-"}), timeout=20)
            first = r.read(32768); log(f"primeros datos en {(time.time() - t) * 1000:.0f} ms,", r.status, r.headers["Content-Range"])
        except urllib.error.URLError as e:
            log("no llega:", e); return fail()
        if a.reject:
            return fail()
        name = os.path.join(a.dir, f"{sid:03d}-" + url.rsplit("/", 1)[1])
        def rest():
            n = len(first)
            with open(name, "wb") as f:
                f.write(first)
                try:
                    while (b := r.read(65536)):
                        f.write(b); n += len(b)
                except OSError as e:
                    log("descarga cortada", e)
            log("descargada", name, n, "de", r.headers["Content-Length"], f"en {time.time() - t:.2f} s")
        threading.Thread(target=rest, daemon=True).start()
        with LOCK:
            dur = body["media"].get("duration") or 180
            body["media"]["duration"] = dur
            self.media = {"id": sid, "state": "BUFFERING", "pos": body.get("currentTime") or 0, "at": time.time(), "media": body["media"]}
            self.tell_media(rid)
            self.state("PLAYING" if body.get("autoplay", True) else "PAUSED")
        def watch():
            while self.media and self.media["id"] == sid:
                with LOCK:
                    m = self.media
                    if m and m["id"] == sid and m["state"] == "PLAYING" and self.pos() >= dur:
                        m["state"] = "IDLE"
                        log("terminada")
                        self.tell_media(0, full=False, idleReason="FINISHED")
                        self.media = None
                        return
                time.sleep(0.05)
        threading.Thread(target=watch, daemon=True).start()

    def handle(self, c, src, dst, ns, b):
        kind, rid = b.get("type"), b.get("requestId", 0)
        if kind == "PING":
            return c.send(dst, src, ns, {"type": "PONG"})
        if kind == "PONG":
            return
        log("<-", dst.split("-")[0], kind, {k: v for k, v in b.items() if k not in ("type", "requestId", "media", "origin")} or "")
        if ns.endswith(".receiver"):
            if kind == "LAUNCH":
                threading.Thread(target=self.launch, args=(b["appId"], rid), daemon=True).start()
            elif kind == "SET_VOLUME":
                self.volume = b["volume"].get("level", self.volume); self.muted = b["volume"].get("muted", self.muted)
                self.tell_receiver(rid)
            elif kind == "STOP":
                with LOCK:
                    self.app, self.media = None, None
                    self.tell_receiver(rid)
            elif kind == "GET_STATUS":
                self.tell_receiver(rid)
        elif ns.endswith(".media"):
            if not self.app or dst != self.app["transportId"] or (src, dst) not in c.links:
                return log("mensaje a una app a la que no está conectado")
            if kind == "LOAD":
                return threading.Thread(target=self.load, args=(b, rid), daemon=True).start()
            m = self.media
            if kind != "GET_STATUS" and (not m or m["id"] != b.get("mediaSessionId")):
                log("orden para una canción que ya no está")
                return c.send(dst, src, ns, {"type": "INVALID_PLAYER_STATE", "requestId": rid})
            if kind == "PLAY": self.state("PLAYING", rid)
            elif kind == "PAUSE": self.state("PAUSED", rid)
            elif kind == "SEEK":
                m["pos"], m["at"] = b["currentTime"], time.time(); self.state(m["state"], rid)
            elif kind == "STOP":
                m["state"] = "IDLE"; self.tell_media(rid, idleReason="CANCELLED"); self.media = None
            elif kind == "GET_STATUS": self.tell_media(rid)
        elif ns.endswith(".connection"):
            if kind == "CONNECT": c.links.add((src, dst))
            elif kind == "CLOSE": c.links.discard((src, dst))


class Client:
    def __init__(self, s):
        self.s, self.links, self.lock = s, set(), threading.Lock()

    def send(self, src, dst, ns, body):
        try:
            with self.lock:
                self.s.sendall(pack(src, dst, ns, body))
        except OSError:
            pass

    def read(self, n):
        out = b""
        while len(out) < n:
            b = self.s.recv(n - len(out))
            if not b:
                raise EOFError
            out += b
        return out

    def run(self):
        SP.clients.append(self)
        ping = threading.Event()
        def beat():
            while not ping.wait(5):
                self.send("Tr@n$p0rt-0", "Tr@n$p0rt-0", NS + "tp.heartbeat", {"type": "PING"})
        threading.Thread(target=beat, daemon=True).start()
        try:
            while True:
                m = self.read(struct.unpack(">I", self.read(4))[0])
                with LOCK:
                    SP.handle(self, *unpack(m))
        except (EOFError, OSError) as e:
            log("conexión cerrada", type(e).__name__)
        ping.set()
        SP.clients.remove(self)


# ------------------------------------------------------------------ anuncio en la red
def dns_name(n):
    return b"".join(bytes([len(x.encode())]) + x.encode() for x in n) + b"\0"


def mdns():
    svc = ["_googlecast", "_tcp", "local"]
    inst = [a.model.replace(" ", "-") + "-" + a.id] + svc
    host = [a.id, "local"]
    def rr(name, kind, data, ttl=120, flush=True):
        return dns_name(name) + struct.pack(">HHIH", kind, 0x8001 if flush else 1, ttl, len(data)) + data
    txt = b"".join(bytes([len(x.encode())]) + x.encode() for x in (f"id={a.id}", "ve=05", f"md={a.model}", f"fn={a.name}", "ca=199172", "st=0"))
    answer = struct.pack(">HHHHHH", 0, 0x8400, 0, 1, 0, 3) + rr(svc, 12, dns_name(inst), flush=False) + rr(inst, 16, txt) \
        + rr(inst, 33, struct.pack(">HHH", 0, 0, a.port) + dns_name(host)) + rr(host, 1, socket.inet_aton(a.ip))
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    if hasattr(socket, "SO_REUSEPORT"):
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
    s.bind(("", 5353))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, socket.inet_aton("224.0.0.251") + socket.inet_aton(a.ip))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton(a.ip))
    while True:
        q, who = s.recvfrom(9000)
        if len(q) > 12 and not q[2] & 0x80 and b"_googlecast" in q:
            unicast = who[1] != 5353 or q[-2] & 0x80
            log("buscan altavoces desde", who, "directa" if unicast else "a todos")
            s.sendto(answer, who if unicast else ("224.0.0.251", 5353))


def control():
    s = socket.create_server(("127.0.0.1", a.control))
    while True:
        c, _ = s.accept()
        cmd = c.makefile().readline().split()
        with LOCK:
            log("== mando:", *cmd)
            k = cmd[0]
            if k == "pause": SP.state("PAUSED")
            elif k == "play": SP.state("PLAYING")
            elif k == "volume": SP.volume = float(cmd[1]); SP.tell_receiver()
            elif k == "mute": SP.muted = not SP.muted; SP.tell_receiver()
            elif k == "close": SP.close_app()
            elif k == "takeover":
                SP.media = {"id": 999, "state": "PLAYING", "pos": 0, "at": time.time(), "media": {"contentId": "https://otra.example/x.mp3", "duration": 100}}
                SP.tell_media()
            elif k == "die": os._exit(0)
            m = SP.media
            c.sendall(json.dumps({"volume": SP.volume, "muted": SP.muted, "app": bool(SP.app), "state": m and m["state"], "pos": m and round(SP.pos(), 1),
                                  "title": m and m["media"].get("metadata", {}).get("title"), "clients": len(SP.clients)}, ensure_ascii=False).encode() + b"\n")
        c.close()


SP = Speaker()
cert, key = os.path.join(a.dir, "cert.pem"), os.path.join(a.dir, "key.pem")
if not os.path.exists(cert):
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", key, "-out", cert, "-days", "2", "-subj", "//CN=altavoz" if os.name == "nt" else "/CN=altavoz"],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(cert, key)
threading.Thread(target=control, daemon=True).start()
if not a.no_mdns:
    threading.Thread(target=mdns, daemon=True).start()
srv = socket.create_server((a.ip, a.port))
log("listo en", (a.ip, a.port))
while True:
    c, who = srv.accept()
    try:
        c = ctx.wrap_socket(c, server_side=True)
    except (ssl.SSLError, OSError) as e:
        log("saludo fallido", e); continue
    log("conexión de", who, c.version())
    threading.Thread(target=Client(c).run, daemon=True).start()
