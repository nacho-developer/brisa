#!/usr/bin/env python3
"""Avisos al terminar órdenes y turnos de Claude, con un `claude` falso. Mismo uso que ui.py."""
import os, shutil, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-avisos-"))
HOME = f"{OUT}/home"
shutil.rmtree(HOME, ignore_errors=True)
os.makedirs(f"{HOME}/.config/brisa")
if os.path.exists(f"{OUT}/session"):
    os.remove(f"{OUT}/session")
open(f"{HOME}/.config/brisa/config.toml", "w").write("notify_after = 1\n")
open(f"{HOME}/.zshrc", "w").write(f"path=({HOME} $path)\n")
# Hace lo que Claude Code: ejecuta el gancho y emite la secuencia que devuelve.
open(f"{HOME}/claude", "w").write('''#!/usr/bin/env python3
import json, subprocess, sys, time
hooks = json.loads(sys.argv[2])["hooks"]
def fire(event):
    cmd = hooks[event][0]["hooks"][0]["command"]
    out = subprocess.run(["sh", "-c", cmd], input="{}", text=True, capture_output=True, check=True).stdout
    sys.stdout.write(json.loads(out)["terminalSequence"]); sys.stdout.flush()
time.sleep(1); fire("Notification"); time.sleep(1.5); fire("Stop"); time.sleep(3)
''')
os.chmod(f"{HOME}/claude", 0o755)

b = Brisa(OUT, HOME=HOME, ZDOTDIR=HOME, BRISA_SUPPORT=OUT, CLAUDE_CONFIG_DIR=f"{HOME}/.claude")
send, expect = b.send, b.expect
try:
    expect("prompt=true", "arranque")
    send(r"type sleep 1.2\n", 1.8); expect("notes=[] alerts=[None]", "mirando el panel no avisa")
    send("blur 1"); send(r"type sleep 0.2\n", 0.8); expect("notes=[]", "una orden corta no avisa")
    send(r"type sleep 1.2\n", 0.3); expect('notes=["sleep 1.2 | Ha terminado en 1 s · ~"] alerts=[Some(Done)]', "avisa al terminar")
    send(r"type (sleep 1.1; exit 3)\n", 0.3); expect('Ha fallado (código 3) tras 1 s · ~"] alerts=[Some(Failed)]', "avisa del fallo")
    send(r"type sleep 9\n", 1.4); send("type \x03", 0.6)
    b.check(b.state().count("sleep 9") == 0, "Ctrl+C no avisa")
    send("blur 0", 0.3); expect("alerts=[None]", "al volver se quita la marca")

    before = b.state().count(" | ")
    send(r"type sleep 1.5; false\n", 0.2); send("key cmd+t", 0.3)
    expect("alerts=[Some(Failed), None]", "otra pestaña: solo la marca")
    b.shot("marca")
    b.check(b.state().count(" | ") == before, "sin notificación con Brisa delante")
    send("key cmd+1", 0.3); expect("alerts=[None, None]", "al ir a la pestaña se quita")

    send("blur 1"); send(r"type claude\n", 0.5)
    expect('"Claude necesita tu permiso | ~"] alerts=[Some(Wait)', "Claude pide permiso")
    b.shot("claude")
    expect('"Claude ha terminado | ~"] alerts=[Some(Done)', "Claude termina un turno")
    send("type \x03", 0.6)
    n = b.state().count("Claude")
    send(r"type print -n '\\e]2;brisa-claude;done\\a'; sleep 0.3\n", 0.8)
    b.check(b.state().count("Claude") == n, "otro programa no puede hacerse pasar por Claude")
finally:
    b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
