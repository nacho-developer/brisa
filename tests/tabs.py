#!/usr/bin/env python3
"""Reordenar y renombrar pestañas. Mismo uso que ui.py."""
import os, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-pestanas-"))
os.makedirs(OUT, exist_ok=True)
SES = f"{OUT}/session"
if os.path.exists(SES):
    os.remove(SES)
b = Brisa(OUT, BRISA_SUPPORT=OUT)
send, expect = b.send, b.expect

def twice(x, y):
    time.sleep(0.45)
    send(f"click {x} {y}", 0); send(f"click {x} {y}", 0.2)

try:
    expect("prompt=true", "arranque")
    send("resize 900 640", 0.6)

    # Carpeta de trabajo en el Finder.
    send("type cd /usr/lib\\n"); expect('cwd="/usr/lib"', "cambiar de carpeta"); expect("prompt=true", "lista")
    send("click 125 18", 0.3); expect('finder | /usr/lib"', "el botón abre la carpeta de trabajo")
    b.shot("carpeta"); send("type cd\\n"); expect("prompt=true", "lista")

    # Nombres.
    send("key cmd+t", 0.3); expect("tabs=2 active=1", "segunda pestaña"); expect("prompt=true", "lista")
    send("key cmd+t", 0.3); expect("tabs=3 active=2", "tercera pestaña"); expect("prompt=true", "lista")
    twice(100, 215)
    b.shot("renombrar-vacia")
    send("rename servidor ñ"); b.shot("renombrar"); send("rename enter")
    expect('"servidor ñ"]', "doble clic renombra")
    send("key cmd+shift+r"); send("rename zzz"); send("rename esc")
    expect('"servidor ñ"]', "Esc descarta el cambio")
    send("click 100 100", 0.5); send("key cmd+shift+r"); send("rename primera"); send("click 100 160", 0.3)
    expect('names=["primera"', "cambiar de pestaña guarda el nombre")
    send("key cmd+p"); send("search servid"); expect("cards=1", "se busca por nombre"); send("enter")

    # Orden: tarjetas de 58 puntos desde y = 79.
    time.sleep(0.45)
    send("lift 100 215 110 95"); b.shot("arrastrar"); send("drop")
    expect('active=0', "arrastrar arriba del todo")
    expect('names=["servidor ñ", "primera", ', "nuevo orden")
    time.sleep(0.45)
    send("drag 100 100 100 600", 0.3)
    expect('active=2', "arrastrar más allá del final")
    expect('"servidor ñ"]', "queda la última")
    time.sleep(0.45)
    send("drag 100 215 102 217", 0.3)
    expect("active=2", "un clic con temblor no mueve nada")
    send("key cmd+b", 0.4); b.shot("carpeta-arriba")
    time.sleep(0.45)
    send("lift 620 18 160 18"); b.shot("arrastrar-arriba"); send("drop")
    expect('active=0', "también con las pestañas arriba")
    expect('names=["servidor ñ", "primera", ', "nuevo orden arriba")
    twice(200, 18); send("rename  2"); b.shot("renombrar-arriba"); send("rename enter")
    expect('names=["servidor ñ 2"', "renombrar arriba")
    time.sleep(1.5)
    text = open(SES).read()
    b.check("name servidor ñ 2\n" in text and text.index("servidor") < text.index("primera"), "se guardan nombre y orden", text)
    b.app.kill(); b.app.wait()
    b.start(BRISA_SUPPORT=OUT)
    expect('names=["servidor ñ 2", "primera", ', "se recuperan al abrir")
    send("key cmd+shift+r")
    for _ in range(12):
        send("rename back", 0.02)
    send("rename enter")
    b.check('names=["servidor' not in b.state(), "un nombre vacío devuelve el automático")
finally:
    if b.app.poll() is None:
        b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
