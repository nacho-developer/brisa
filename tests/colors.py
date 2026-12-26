#!/usr/bin/env python3
"""Colores al escribir y en las salidas, con un HOME inventado. Mismo uso que ui.py."""
import os, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-col-"))
HOME, WORK, RES = f"{OUT}/home", f"{OUT}/work", f"{OUT}/res"
for d in (HOME, f"{WORK}/carpeta", f"{WORK}/con espacio"):
    os.makedirs(d, exist_ok=True)
for f, size in (("main.rs", 300), ("datos.json", 40_000), ("foto.png", 3_000_000), ("notas.md", 10), ("copia.zip", 9), ("app.log", 5), ("vacio.txt", 0)):
    open(f"{WORK}/{f}", "w").write("x" * size)
open(f"{WORK}/salida.txt", "w").write("""\
error[E0308]: mismatched types --> src/main.rs:12:5
warning: unused import in ./lib/util.py:7
test result: ok. 12 passed; 0 failed; finished in 1.34s
{"id": "9f2c1ab", "ok": true, "color": "#ff8800", "web": "https://brisa.dev/a"}
2026-01-31T12:30:01Z INFO 192.168.1.20 -> 10.0.0.7:8080 took 35ms
2026-01-31T12:30:09Z ERROR 192.168.1.20 -> 10.0.0.7:8080 took 12.5s
LANG=es_ES.UTF-8 HOME=/Users/ana  #1e90ff #d6fbb4
  -v, --verbose   Descarga 4.2 MB en ~/Library/Caches (commit 9f2c1ab)
""")
# ^T anota la línea y sus colores: así se comprueba sin mirar píxeles.
open(f"{HOME}/.zshrc", "w").write(f"""
cd {WORK}
dump() {{
  local e c; local -a p n
  {{ for e in $region_highlight; do
    [[ $e == *memo=brisa* ]] || continue
    p=(${{=e}}); c=${{${{p[3]#fg=}}%%,*}}
    # Varios nombres comparten tono: interesa el papel, no la extensión.
    n=(${{(ok)_brisa_color[(R)$c]}}); n=(${{n:#.*}})
    print -r -- "${{BUFFER[p[1]+1,p[2]]}}=$n[1]"
  done }} > {RES}
}}
zle -N dump; bindkey '^T' dump
""")

b = Brisa(OUT, HOME=HOME, ZDOTDIR=HOME, BRISA_SUPPORT=OUT)
send = b.send

def typed(text, want, shot=None):
    if os.path.exists(RES):
        os.remove(RES)
    send("type " + text, 0.35)
    if shot:
        b.shot(shot)
    send("type \x14", 0.3)
    got = open(RES).read().split("\n")[:-1] if os.path.exists(RES) else None
    b.check(got == want, text, f"\n      esperado {want}\n      hay      {got}")
    send("type \x15", 0.2)

try:
    b.expect("prompt=true", "arranque"); time.sleep(0.5)
    typed("ls -l carpeta main.rs nada", ["ls=cmd", "-l=opt", "carpeta=dir", "main.rs=sub"], "escribir")
    typed("noexiste-xyz a", ["noexiste-xyz=bad"])
    typed("whoam", [])
    typed("sudo rm -rf carpeta && git push --force", ["sudo=warn", "rm=cmd", "-rf=bad", "carpeta=bad", "&&=op", "git=cmd", "push=sub", "--force=warn"], "peligro")
    typed("echo 'ñ é' $HOME > main.rs", ["echo=cmd", "'ñ é'=str", "$HOME=var", ">=op", "main.rs=warn"])
    typed("echo x > nuevo.txt", ["echo=cmd", ">=op"])
    typed("echo x >> main.rs | cat 'con espacio'", ["echo=cmd", ">>=op", "main.rs=sub", "|=op", "cat=cmd", "'con espacio'=dir"])
    typed("echo 'sin cerrar", ["echo=cmd", "'sin cerrar=str"])
    typed("A=1 for", ["A=1=var", "for=op"])
    typed("echo ñandú 日本 carpeta", ["echo=cmd", "carpeta=dir"])
    for c in ("ls", "ls -lh", "cat salida.txt"):
        send(f"type {c}\\n", 0.6)
    b.shot("salida")
    send("resize 620 700", 0.8); b.shot("estrecha")
    b.expect("prompt=true", "todo sigue en orden")
finally:
    b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
