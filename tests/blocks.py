#!/usr/bin/env python3
"""Acciones de cada bloque: copiar la orden, copiar la salida y repetir. Mismo uso que ui.py."""
import os, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-bloques-"))
os.makedirs(OUT, exist_ok=True)
b = Brisa(OUT)
send, expect = b.send, b.expect

def act(n, what, buttons):
    send(f"act {n} {what}", 0)
    got = b.app.stdout.readline().strip()
    b.check(got == buttons, f"botones del bloque {n}: {buttons}", got)
    time.sleep(0.2)

ALL, NO_OUT = "[Command, Output, Repeat]", "[Command, Repeat]"
try:
    expect("prompt=true", "arranque")
    send("resize 900 640", 0.6)

    send(rf"type cd {OUT}\n", 0.5)
    act(0, "nada", NO_OUT)
    send(r"type print -l uno '' 'dos  x'\n", 0.5)
    act(0, "output", ALL)
    expect(r'copiado | uno\n\ndos  x"', "copia solo la salida")
    b.shot("acciones")
    act(0, "command", ALL)
    expect("copiado | print -l uno '' 'dos  x'\"", "copia la orden")
    send(r"type for i in 1 2; do\n", 0.3)
    send(r'type echo "n%3B$i"; done\n', 0.6)
    act(0, "output", ALL)
    expect(r'copiado | n%3B1\nn%3B2"', "orden de varias líneas: la salida empieza donde debe")
    act(0, "command", ALL)
    expect(r'copiado | for i in 1 2; do\necho', "orden de varias líneas entera")
    largo = "x" * 300
    send(rf"type echo {largo} | wc -c\n", 0.6)
    act(0, "output", ALL)
    expect('301"]', "orden que ocupa varias filas")
    send("resize 700 640", 0.6)
    act(0, "output", ALL)
    b.check(b.state().split("notes=")[1].split("] alerts")[0].endswith('301"'), "igual tras cambiar el ancho")
    send("resize 900 640", 0.6)
    send(r"type echo vez >> veces; wc -l < veces\n", 0.6)
    send("type a medias", 0.3)
    act(0, "repeat", ALL)
    time.sleep(0.6)
    b.check(open(f"{OUT}/veces").read() == "vez\n" * 2, "repite la orden")
    send("type \x15", 0.2)
    send(r"type for i in 1 2; do\n", 0.3)
    send(r"type echo $i >> bucle; done\n", 0.5)
    act(0, "repeat", NO_OUT)
    time.sleep(0.6)
    b.check(open(f"{OUT}/bucle").read() == "1\n2\n" * 2, "repite una orden de varias líneas")
    send(r"type seq 1 200\n", 0.6)
    act(0, "output", ALL)
    expect(r"199\n200", "copia una salida que no cabe en pantalla")
    b.check(r"copiado | 1\n2\n3\n" in b.state(), "desde su principio")
    send(r"type sleep 1.5\n", 0.3)
    act(0, "nada", "[]")
    expect("prompt=true", "termina")
finally:
    if b.app.poll() is None:
        b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
