#!/bin/bash
# Prueba el acceso al móvil por cable en Linux con el móvil simulado (como root, con vhci_hcd).
# Uso: tools/test_linux_phone.sh BINARIO_DE_PRUEBAS   (el que da `cargo test --no-run`)
T=$1; HERE=$(cd "$(dirname "$0")" && pwd); D=$(mktemp -d); bad=0
modprobe vhci-hcd || exit 1
fill() { rm -rf "$D/m"; mkdir -p "$D/m/Android/media/com.dusthandler.kachiri/sync" "$D/m/Music/Kachiri/Año Ñ" "$D/m/DCIM"
         echo "id=falso" > "$D/m/Android/media/com.dusthandler.kachiri/sync/device.txt"; head -c 3000000 /dev/urandom > "$D/m/Music/Kachiri/Año Ñ/01 una.mp3"; }
start() { python3 "$HERE/fake_phone.py" "$D/m" "$@" > "$D/log" 2>&1 & P=$!; for _ in $(seq 40); do grep -qs MTP /sys/bus/usb/devices/*/interface && break; sleep .1; done; sleep .3; }
stop() { kill $P 2>/dev/null; wait $P 2>/dev/null; sleep .5; }
run() { timeout 60 "$T" "$1" --ignored --exact --nocapture --test-threads 1 2>&1; }
check() { if grep -q "$2" <<<"$3"; then echo "bien  $1"; else echo "MAL   $1"; echo "$3" | tail -15; tail -5 "$D/log"; bad=1; fi; }
M=mtp_linux::tests
for how in "" "--no-zlp" "--session-open" "--stale"; do
  fill; start $how; check "todo ${how:-normal}" "test result: ok" "$(run $M::fake_phone)"; stop
done
fill; start --locked; check "bloqueado" "Err(Locked)" "$(run $M::fake_phone_state)"; kill -USR1 $P; sleep .2
check "desbloqueado" 'Ok("abierto")' "$(run $M::fake_phone_state)"; stop
rm -rf "$D/m/Android"; start; check "sin carpeta Android (modo fotos)" "Err(NotFileTransfer)" "$(run $M::fake_phone_state)"; stop
check "nada conectado" "ESTADO \[\] None" "$(run $M::fake_phone_state)"
fill; start --unplug-after 9000000; check "desenchufar a mitad de copia" "NotConnected" "$(run $M::fake_phone)"; stop
fill; ( run $M::fake_phone_watch > "$D/watch" ) & W=$!; sleep 1; start; sleep 1; stop; wait $W
check "aviso al conectar" "AVISO \[Found" "$(cat "$D/watch")"; [ "$(grep -c AVISO "$D/watch")" = 3 ] || { echo "MAL   avisos: $(cat "$D/watch")"; bad=1; }
# Ocupado: otro proceso con la interfaz cogida, haciéndose pasar por el servicio de KDE.
fill; start
N=$(for d in /sys/bus/usb/devices/*; do [ -f $d/busnum ] && grep -qs MTP $d/*/interface && printf '/dev/bus/usb/%03d/%03d' $(cat $d/busnum) $(cat $d/devnum); done)
cat > "$D/hold.py" <<PY
import fcntl, os, struct, sys, time
open("/proc/self/comm","w").write(sys.argv[2])
fd = os.open(sys.argv[1], os.O_RDWR); fcntl.ioctl(fd, 0x8004550F, struct.pack("I", 0)); print("cogido", flush=True); time.sleep(60)
PY
python3 "$D/hold.py" "$N" kiod6 & H=$!; sleep .7
check "ocupado por el explorador" 'Err(Busy { by: "", file_manager: true })' "$(run $M::fake_phone_state)"
check "soltarlo" 'Ok("abierto")' "$(run $M::fake_phone_release)"; kill -0 $H 2>/dev/null && { echo "MAL   sigue cogido"; bad=1; }
python3 "$D/hold.py" "$N" otroprograma & H=$!; sleep .7
check "ocupado por otro" 'Err(Busy { by: "otroprograma", file_manager: false })' "$(run $M::fake_phone_state)"
run $M::fake_phone_release >/dev/null; kill -0 $H 2>/dev/null && echo "bien  a otro programa no se le toca" || { echo "MAL   ha cerrado otro programa"; bad=1; }
kill $H 2>/dev/null; stop; rm -rf "$D"
[ $bad = 0 ] && echo "TODO BIEN"; exit $bad
