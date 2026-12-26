#!/usr/bin/env python3
"""Buscar en la salida y ventana oculta. Mismo uso que ui.py."""
import os, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-find-"))
os.makedirs(OUT, exist_ok=True)
if os.path.exists(f"{OUT}/session"):
    os.remove(f"{OUT}/session")
b = Brisa(OUT, BRISA_SUPPORT=OUT)
send, expect = b.send, b.expect
try:
    expect("prompt=true", "arranque")
    send(r"type for i in {1..900}; do print fila-$i-Aguja; done\n", 1.0)
    send("key cmd+f"); expect('find=Some(("", 1, 0, true))', "Cmd+F abre el buscador")
    send("find AGUJA-NO"); expect('("AGUJA-NO", 1, 0, true)', "sin resultados")
    b.shot("nada")
    for _ in range(3):
        send("find back", 0.02)
    expect('visible=Some("fila-900-Aguja")', "sin distinguir mayúsculas, empieza por lo último")
    expect(', 901, 901, true)', "cuenta todas, también la orden")
    send("find enter"); expect('visible=Some("fila-899-Aguja")', "Intro va a la anterior")
    for _ in range(10):
        send("find back", 0.02)
    send("find fila-123-"); expect('("fila-123-", 1, 1, true)) visible=Some("fila-123-Aguja")', "salta a la coincidencia lejana")
    b.shot("lejos")
    send("find enter"); expect('visible=Some("fila-123-Aguja")', "con una sola, da la vuelta")
    # Con el buscador abierto se puede seguir usando la shell.
    send("click 500 400", 0.2); expect("1, 1, false)", "clic fuera devuelve el teclado a la shell")
    send(r"type for i in {1..40}; do print nueva-$i; done; print fila-123-bis\n", 0.8)
    expect('("fila-123-", 1, 3, false)', "se actualiza con la salida nueva sin perder el sitio")
    send("key cmd+g"); expect(', 3, false)', "Cmd+G funciona sin teclear en el buscador")
    send("key cmd+f"); expect(", 3, true)", "Cmd+F devuelve el teclado")
    send("find esc"); expect("find=None", "Esc cierra")

    # Historial lleno (5000 líneas) y avalancha con el buscador abierto.
    send(r"type seq 1 60000; print MARCA; seq 1 200\n", 2.0)
    send("key cmd+f"); send("find marca"); expect('visible=Some("MARCA")', "encuentra con el historial lleno")
    send("click 500 400", 0.2)
    send(r"type seq 1 500\n", 0.8); expect('("marca", 1, 1, false)', "sigue la coincidencia aunque se mueva")
    send("key cmd+g"); send("key cmd+g"); expect('MARCA")', "y se puede volver a ella")
    send("key cmd+f"); send("key cmd+k", 0.4); expect(', 0, ', "limpiar la pantalla vacía los resultados")
    send("find esc")

    send(r"type yes avalancha\n", 1.0); send("type \x03", 0.5)
    send(r"type print fin-de-avalancha\n", 0.5)
    b.shot("tras-avalancha")
    send("key cmd+f"); send("find fin-de-ava"); expect('visible=Some("fin-de-avalancha")', "tras una avalancha se ve lo último")
    send("find esc")
    send("hide", 0.5); expect("prompt=true", "sigue viva tras soltar la memoria de dibujo")
    send("key cmd+t", 0.5); expect("tabs=2", "y se puede seguir usando")
finally:
    b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
