#!/usr/bin/env python3
"""Menús de carpeta, rama y Node, con un proyecto inventado. Mismo uso que ui.py."""
import os, shutil, subprocess, sys, tempfile, time

from driver import Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-menu-"))
HOME, WORK, REM, RES = f"{OUT}/home", f"{OUT}/work", f"{OUT}/remoto", f"{OUT}/res"
for d in (HOME, WORK, REM):
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
for f in (RES, f"{OUT}/medias", f"{OUT}/session"):
    if os.path.exists(f):
        os.remove(f)
for d in ("src/dentro", "a b's $(x)", ".oculta", "-raro", *(f"m{i:02}" for i in range(15))):
    os.makedirs(f"{WORK}/{d}")
open(f"{WORK}/package.json", "w").write("{}")
for v in ("v18.20.4", "v22.9.0", "v22.11.0"):
    os.makedirs(f"{OUT}/fnm/node-versions/{v}", exist_ok=True)
git = lambda *a, cwd=WORK: subprocess.run(
    ["git", "-c", "user.name=x", "-c", "user.email=x@x", "-c", "commit.gpgsign=false", *a], cwd=cwd, check=True, capture_output=True)
git("init", "-q", "-b", "main", REM)
git("commit", "-q", "--allow-empty", "-m", "x", cwd=REM)
git("branch", "solo-remota", cwd=REM)
git("init", "-q", "-b", "main")
git("remote", "add", "origin", REM); git("fetch", "-q"); git("reset", "-q", "--hard", "origin/main")
git("branch", "feat/uno")
# `node` y `fnm` falsos: lo que importa es la orden que reciben.
os.makedirs(f"{OUT}/bin", exist_ok=True)
for n, body in (("node", "echo v22.9.0"), ("fnm", f'echo "$@" > {RES}')):
    open(f"{OUT}/bin/{n}", "w").write(f"#!/bin/sh\n{body}\n")
    os.chmod(f"{OUT}/bin/{n}", 0o755)
open(f"{HOME}/.zshrc", "w").write(f"path=({OUT}/bin $path)\ncd {WORK}\n")

b = Brisa(OUT, HOME=HOME, ZDOTDIR=HOME, BRISA_SUPPORT=OUT, FNM_DIR=f"{OUT}/fnm", NVM_DIR=f"{OUT}/nada")
send, expect = b.send, b.expect
try:
    expect('branch="main"', "arranque")
    send("chip folder"); expect('menu=Some((["..", "-raro", "a b\'s $(x)", "m00"', "lista las carpetas, sin las ocultas")
    b.shot("carpetas")
    send("wheel -9"); send("menu esc"); expect("menu=None", "Esc cierra")
    send("chip folder"); send("menu ocul"); expect("menu=Some(([], 0", "las ocultas no salen al buscar")
    send("menu esc"); send("chip folder"); send("menu ."); expect('".oculta"', "salvo con un punto")
    send("menu esc")

    send("type echo a medias", 0.4)
    send("chip folder"); send("menu sr"); expect('menu=Some((["src"], 0', "filtra al escribir")
    send("menu enter"); expect('work/src"', "Intro cambia de carpeta")
    send(rf"type  > {OUT}/medias\n", 0.5)
    b.check(os.path.exists(f"{OUT}/medias") and open(f"{OUT}/medias").read() == "a medias\n", "lo que había escrito vuelve")
    send("chip folder"); expect('".."', "lista la nueva carpeta"); send("row 0")
    expect('work"', "un clic en .. sube")
    for name in ("a b's $(x)", "-raro"):
        send("chip folder"); send(f"menu {name}"); expect(", 0, true)", "encuentra " + name); send("menu enter")
        expect(f'work/{name}"', "entra en " + name)
        send(r"type cd ..\n", 0.4)

    send("chip branch"); expect('"solo-remota"], 0, true', "lista ramas locales y remotas")
    b.shot("ramas")
    send("menu feat"); send("menu enter"); expect('branch="feat/uno"', "cambia de rama")
    send("chip branch"); send("menu solo"); expect('["solo-remota"]', "busca la remota"); send("menu enter")
    expect('branch="solo-remota"', "crea la rama a partir de la remota")

    send("chip node"); expect('menu=Some((["v22.11.0", "v22.9.0", "v18.20.4"], 0', "versiones de Node, la más nueva primero")
    b.shot("node")
    send("menu down"); send("menu enter", 0.4)
    b.check(not os.path.exists(RES), "elegir la actual no hace nada")
    send("chip node"); send("menu 18"); expect('["v18.20.4"]', "filtra versiones"); send("menu enter", 0.5)
    b.check(os.path.exists(RES) and open(RES).read() == "use v18.20.4\n", "usa fnm")

    send("chip folder", 0.3); send("click 900 200"); expect("menu=None", "clic fuera cierra")
    send("key cmd+d", 0.6); send("chip folder", 0.4); b.shot("dividido"); send("menu src"); send("menu enter")
    expect('work/src"', "funciona en paneles divididos")
finally:
    b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
