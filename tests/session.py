#!/usr/bin/env python3
"""Aviso al cerrar y restauración de la sesión. Mismo uso que ui.py."""
import os, subprocess, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-sesion-"))
for d in ("uno", "dos ñ", "tres"):
    os.makedirs(f"{OUT}/{d}", exist_ok=True)
SES = f"{OUT}/session"
if os.path.exists(SES):
    os.remove(SES)
# Salir como lo hacen ⌘Q y el Dock: pide a la app que termine.
QUIT = f"{OUT}/quit"
open(f"{QUIT}.swift", "w").write(
    "import AppKit\nNSRunningApplication(processIdentifier: Int32(CommandLine.arguments[1])!)!.terminate()\nThread.sleep(forTimeInterval: 0.3)\n")
subprocess.run(["swiftc", "-o", QUIT, f"{QUIT}.swift"], check=True)
quit_app = lambda: subprocess.run([QUIT, str(b.app.pid)], check=True)

b = Brisa(OUT, BRISA_SUPPORT=OUT)
send, expect = b.send, b.expect
try:
    expect("prompt=true", "arranque")
    send(rf"type cd {OUT}/uno\n", 0.5)
    send("key cmd+d", 0.3); expect("prompt=true", "segundo panel")
    send(rf"type cd '{OUT}/dos ñ'\n", 0.5)
    send("drag 663 300 540 300", 0.4)
    send("key cmd+t", 0.3); expect("prompt=true", "segunda pestaña")
    send(rf"type cd {OUT}/tres\n", 0.5)
    send("resize 900 560", 0.5)
    send("drag 246 300 320 300", 0.3); expect("side=320", "arrastrar el borde ensancha la barra lateral")
    send("move 320 300"); b.shot("lateral-ancha")
    send("drag 320 300 20 300", 0.3); expect("side=180", "tiene un ancho mínimo")
    b.shot("lateral-estrecha")
    send("drag 180 300 899 300", 0.3); expect("side=480", "tiene un ancho máximo")
    time.sleep(0.5)
    send("click 480 300", 0); send("click 480 300", 0.3)
    expect("side=246", "doble clic recupera el ancho inicial")
    time.sleep(0.5)
    send("drag 246 300 300 300", 0.3)

    send(r"type sleep 300\n", 0.5)
    send("key cmd+w", 0.2)
    expect("dialog=Some([\"sleep 300\"])", "Cmd+W avisa si hay algo en marcha")
    b.shot("aviso-panel")
    send("dialog esc", 0.2)
    expect("tabs=2", "Esc no cierra nada")
    expect("dialog=None", "Esc quita el aviso")
    send("closewindow", 0.2)
    expect("dialog=Some", "el botón rojo avisa")
    send("dialog esc", 0.2)
    quit_app()
    b.check(b.app.poll() is None, "Cmd+Q no sale sin preguntar")
    expect("dialog=Some", "Cmd+Q avisa")
    b.shot("aviso-salir")
    send("dialog esc", 0.2)
    send("key cmd+n", 0.3); expect("windows=2", "segunda ventana")
    expect("prompt=true", "segunda ventana lista")
    send("resize 700 400", 1.6)
    text = open(SES).read()
    b.check(text.count("window ") == 2 and text.count("pane ") == 4, "se guarda sola", text)
    b.app.kill(); b.app.wait()

    # Cierre brusco: se recupera lo último guardado.
    b.start(BRISA_SUPPORT=OUT)
    expect("windows=2", "recupera las dos ventanas tras un cierre brusco")
    expect("prompt=true", "shell lista")
    size = b.state().split("size=")[1].split()[0]
    send(r"type exit\n", 0.6)
    expect("windows=1 tabs=2 active=1 panes=1", "recupera las pestañas")
    expect(f'cwd="{OUT}/tres"', "recupera la carpeta")
    expect("dialog=None", "sin comandos en marcha")
    expect("side=300", "recupera el ancho de la barra lateral")
    send("key ctrl+tab", 0.4)
    expect("panes=2", "recupera la división")
    expect(f'cwd="{OUT}/dos ñ"', "recupera el foco y la carpeta con ñ")
    b.shot("restaurada")
    time.sleep(0.8)
    quit_app()
    b.app.wait(timeout=4)
    b.check(True, "Cmd+Q sale directamente si no hay nada en marcha")
    text = open(SES).read()
    b.check(text.count("window ") == 1 and "tres" in text, "la sesión queda guardada al salir", text)

    # Cerrar panel a panel: la próxima vez se empieza de cero.
    b.start(BRISA_SUPPORT=OUT)
    expect("prompt=true", "tercer arranque")
    for _ in range(3):
        send("key cmd+w", 0.4)
        if b.app.poll() is not None:
            break
    b.app.wait(timeout=4)
    b.check("pane" not in open(SES).read(), "cerrar todo a mano vacía la sesión")

    open(SES, "w").write("basura\nwindow")
    b.start(BRISA_SUPPORT=OUT)
    expect("windows=1 tabs=1", "una sesión dañada no impide abrir")
    quit_app()
finally:
    if b.app.poll() is None:
        b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
