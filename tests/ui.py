#!/usr/bin/env python3
"""Prueba de interfaz: conduce Brisa por stdin y comprueba el estado.

    cargo build --release --features selftest --target-dir target/selftest
    python3 tests/ui.py [carpeta-de-capturas]
"""
import os, subprocess, sys, tempfile, time

from driver import Brisa

OUT = sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-ui-")
os.makedirs(OUT, exist_ok=True)
b = Brisa(OUT)
app, send, expect, shot, state = b.app, b.send, b.expect, b.shot, b.state
with open(f"{OUT}/muestra.txt", "w") as f:
    f.write("\x1b[1mbold\x1b[0m \x1b[3mitalic\x1b[0m \x1b[4munder\x1b[0m \x1b[9mstrike\x1b[0m \x1b[31mred \x1b[92mgreen "
            "\x1b[38;2;255;150;0mtruecolor\x1b[0m \x1b[44m azul \x1b[7m inv \x1b[0m\n"
            "ñáü e\u0301 日本語 🚀 👨‍👩‍👧 🇪🇸 ✓ → λ\n"
            "╭──┬──╮ ┏━━┓ ╔══╦══╗ ▁▂▃▄▅▆▇█\n│ab│cd│ ┃xx┃ ║ab║cd║ ░▒▓█ ▛▜▙▟\n╰──┴──╯ ┗━━┛ ╚══╩══╝\n")

REPO = f"{OUT}/proyecto-demo"
os.makedirs(f"{REPO}/src", exist_ok=True)
subprocess.run(["git", "init", "-q", "-b", "feat/diseño", REPO], check=True)
open(f"{REPO}/package.json", "w").write("{}")
for n in range(6):
    open(f"{REPO}/fichero{n}.txt", "w").write("x")

try:
    time.sleep(1.5)
    expect("windows=1 tabs=1 active=0 panes=1", "arranque")
    expect("prompt=true", "zsh informa de que espera una orden")
    send(rf"type cd {REPO}\n", 0.6)
    expect("proyecto-demo", "cd actualiza el directorio")
    expect("branch=\"feat/diseño\"", "detecta la rama")
    send(r"type claud\n", 0.8)
    send(rf"type cat {OUT}/muestra.txt\n", 0.5)
    shot("1-bloques")
    send(r"type sleep 1.2\n", 0.5)
    expect("prompt=false", "en marcha no hay panel de entrada", 0.3)
    expect("prompt=true", "vuelve el panel al terminar")
    send("type cat fich", 0.3)
    send("type \t", 0.3); send("type \t", 0.6)
    shot("2-completado")
    send("type \x15", 0.3)
    # Clic en la línea de edición: borrar tras el clic quita la letra señalada.
    send("type echo abXcd > clic", 0.4)
    send(f"click {246 + 14 + 8 * 8} 652", 0.4)
    send("type \x7f", 0.2); send(r"type \n", 0.6)
    ok = os.path.exists(f"{REPO}/clic") and open(f"{REPO}/clic").read() == "abcd\n"
    b.check(ok, "clic mueve el cursor en la entrada")
    send(r"type seq 1 300\n", 0.8)
    send("wheel 40"); shot("3-scroll"); send("wheel -400")
    send("key cmd+up"); shot("4-salto"); send("key cmd+down")
    send(r"type vim -u NONE package.json\n", 1.0)
    expect("prompt=false", "vim abierto")
    shot("5-vim")
    send(r"type :q!\n", 0.8)
    expect("prompt=true", "vim cerrado")
    send("key cmd+k", 0.4); send(r"type echo palabra-unica\n", 0.6)
    shot("6-limpio")
    send("key cmd+d", 1.0)
    expect("panes=2", "Cmd+D divide")
    expect("proyecto-demo", "la división hereda el directorio")
    send("key cmd+shift+d", 1.0)
    expect("panes=3", "Cmd+Shift+D divide en horizontal")
    before = state().split("size=")[1].split()[0]
    send("drag 663 300 540 300", 0.5)
    after = state().split("size=")[1].split()[0]
    b.check(before != after, f"arrastrar divisor {before} -> {after}")
    send(r"type ls\n", 0.6)
    shot("7-divisiones")
    send("key cmd+t", 1.0)
    expect("tabs=2 active=1 panes=1 ", "Cmd+T abre pestaña")
    send(r"type cd /usr/share; clear\n", 0.7)
    send("key cmd+t", 1.0)
    send(r"type caffeinate -t 60\n", 0.6)
    expect("cards=3", "tres tarjetas")
    send("key cmd+p"); send("search diseño")
    expect("cards=1", "buscar filtra pestañas")
    shot("8-buscar")
    send("enter")
    expect("active=0 panes=3", "Intro abre el resultado")
    send("key ctrl+tab")
    expect("active=1", "Ctrl+Tab cambia de pestaña")
    send("click 120 215")
    expect("active=2", "clic en tarjeta")
    shot("9-lateral")
    send("key cmd+b", 0.5); shot("10-sin-lateral")
    expect("cards=0", "Cmd+B oculta la barra lateral")
    send("key cmd+b", 0.5)
    send("key cmd+n", 1.2)
    expect("windows=2 tabs=1", "Cmd+N abre ventana")
    send("resize 700 400", 0.8); send("resize 900 500", 0.8)
    send("preedit ´"); shot("11-ventana"); send("preedit ")
    send(r"type exit\n", 1.0)
    expect("windows=1 tabs=3", "exit cierra la ventana")
    for _ in range(5):
        if app.poll() is not None:
            break
        send("key cmd+w", 0.3); send("dialog enter", 0.2)
    app.wait(timeout=5)
    print("ok    cerrar el último panel termina la app")
finally:
    if app.poll() is None:
        app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
