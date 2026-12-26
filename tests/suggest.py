#!/usr/bin/env python3
"""Sugerencias al escribir, con un HOME y un historial inventados. Mismo uso que ui.py."""
import os, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-sug-"))
HOME, WORK, RES = f"{OUT}/home", f"{OUT}/work", f"{OUT}/res"
if os.path.exists(f"{OUT}/session"):
    os.remove(f"{OUT}/session")
for d in (HOME, WORK, f"{WORK}/carpeta con espacio"):
    os.makedirs(d, exist_ok=True)
for f in ("informe-a.txt", "informe-b.txt", "unico.md"):
    open(f"{WORK}/{f}", "w").write("x")
# La orden `r` anota sus argumentos: así se sabe qué se ha ejecutado de verdad.
open(f"{HOME}/.zshrc", "w").write(f"""
HISTFILE={HOME}/hist HISTSIZE=1000 SAVEHIST=1000
r() {{ print -rl -- "$@" > {RES} }}
prueba-larga() {{ r larga }}
alias zzalias='r alias'
cd {WORK}
""")
open(f"{HOME}/hist", "w").write("r viejo uno\nr viejo dos\ncd no-existe\nr [raro] $x\n")

b = Brisa(OUT, HOME=HOME, ZDOTDIR=HOME, BRISA_SUPPORT=OUT)
send = b.send

def run(keys, want, what):
    if os.path.exists(RES):
        os.remove(RES)
    for k in keys:
        send("type " + k, 0.25)
    send(r"type \n", 0.35)
    got = open(RES).read().split("\n")[:-1] if os.path.exists(RES) else None
    b.check(got == want, what, f"\n      esperado {want}, hay {got}")

try:
    b.expect("prompt=true", "arranque"); time.sleep(0.4)
    send("type r vie", 0.4); b.shot("sugerencia")
    run(["\t"], ["viejo", "dos"], "Tab acepta la más reciente del historial")
    run(["r vie"], ["vie"], "Enter ejecuta solo lo escrito")
    run(["r viejo u", "\x1b[C"], ["viejo", "uno"], "flecha derecha acepta")
    run(["r viejo u", "\x05"], ["viejo", "uno"], "Fin acepta")
    run(["r viejo u", "\x1b[D", "\x1b[C", "Z"], ["viejo", "uZ"], "moverse dentro del texto no acepta")
    run(["r [r", "\t", "\x15r bien"], ["bien"], "los corchetes no rompen nada")
    run(["r inf", "\t", "a", "\t"], ["informe-a.txt"], "archivos: completa lo común y luego el resto")
    run(["r 1 carp", "\t"], ["1", "carpeta con espacio/"], "escapa los espacios")
    run(["zzal", "\t"], ["alias"], "nombre de una orden")
    run(["r inf", "\x1b[Z", "b", "\x1b[Z"], ["informe-b.txt"], "Mayús+Tab usa el completado de zsh")
    run(["r uno 1"], ["uno", "1"], "orden para el historial")
    run(["r uno 12"], ["uno", "12"], "otra más larga")
    run(["\x1b[A", "\x1b[A", "\x1b[C"], ["uno", "1"], "recorrer el historial no sugiere")
    send("type cd no-", 0.4); b.shot("cd-inexistente")
    send("type \x15", 0.2)
    send("type r viej", 0.4)
    # Un clic a la derecha del texto no debe aceptar la sugerencia.
    send(f"click {246 + 14 + 8 * 11} 652", 0.4)
    run([], ["viej"], "clic sobre la sugerencia no la acepta")
    send("type r viej", 0.4); send("type \x03", 0.4)
    b.expect("prompt=true", "Ctrl+C vuelve al prompt")
    b.shot("ctrl-c")
    run(["r nuevo"], ["nuevo"], "Ctrl+C descarta lo escrito")
    send(r"type sleep 30\n", 0.4); send("type \x03", 0.4)
    b.expect("prompt=true", "Ctrl+C sigue parando programas")
    run(["r ok"], ["ok"], "todo sigue en orden")
    run(["r 2 inf", "\t", "\t", "\t"], ["2", "informe-a.txt"], "Tab repetido recorre opciones")
finally:
    b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
