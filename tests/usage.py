#!/usr/bin/env python3
"""Uso de Claude, con un historial inventado. Mismo uso que ui.py."""
import datetime, json, os, subprocess, sys, tempfile, time

from driver import BIN, Brisa

OUT = os.path.realpath(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="brisa-uso-"))
CFG = f"{OUT}/claude"
LOG = f"{CFG}/projects/p/s.jsonl"
os.makedirs(os.path.dirname(LOG), exist_ok=True)
for f in ("claude-limits", "claude-usage", "session", "claude/settings.json"):
    if os.path.exists(f"{OUT}/{f}"):
        os.remove(f"{OUT}/{f}")

def line(id, model, out, ago=0):
    t = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=ago)
    return json.dumps({"type": "assistant", "timestamp": t.strftime("%Y-%m-%dT%H:%M:%S.000Z"), "requestId": "r",
                       "message": {"id": id, "model": model, "usage": {"input_tokens": 0, "output_tokens": out}}}) + "\n"

with open(LOG, "w") as f:
    f.write(line("a", "claude-opus-5-6", 10) + line("a", "claude-opus-5-6", 100_000))  # 2 $, repetido
    for d in range(1, 29):
        f.write(line(f"d{d}", "claude-sonnet-5-6", 20_000 * (d % 7 + 1), d))
    f.write(line("viejo", "claude-opus-5-6", 10**6, 60) + line("raro", "claude-futuro-9", 10**6))
    f.write(line("b", "claude-opus-5-6", 50_000).rstrip("\n"))  # A medio escribir

def status(five, week):
    now = int(time.time())
    d = {"rate_limits": {"five_hour": {"used_percentage": five, "resets_at": now + 7200},
                         "seven_day": {"used_percentage": week, "resets_at": now + 3 * 86400}}}
    r = subprocess.run([BIN, "--claude-status"], input=json.dumps(d), text=True, capture_output=True,
                       env={**os.environ, "BRISA_SUPPORT": OUT})
    return r.stdout + r.stderr

# Un `claude` que solo sabe responder a /usage y anota cada consulta.
ASK, ANSWER = f"{OUT}/asked", f"{OUT}/answer"
for f in (ASK, ANSWER):
    if os.path.exists(f):
        os.remove(f)
open(f"{OUT}/claude-usage-bin", "w").write(f"""#!/bin/sh
echo "$@" >> {ASK}
cat {ANSWER}
""")
os.chmod(f"{OUT}/claude-usage-bin", 0o755)
asked = lambda: open(ASK).read().count("-p /usage") if os.path.exists(ASK) else 0
b = Brisa(OUT, BRISA_SUPPORT=OUT, CLAUDE_CONFIG_DIR=CFG, BRISA_CLAUDE_BIN=f"{OUT}/claude-usage-bin")
send, expect = b.send, b.expect
try:
    expect("prompt=true", "arranque")
    expect('usage=Some(("2.000"', "suma el día sin duplicados ni líneas a medias")
    b.shot("uso-sin-limites")
    b.check(status(42, 81) == "", "la status line no escribe nada")
    open(LOG, "a").write("\n")
    send(r"type true\n", 0.2)
    expect('usage=Some(("3.000"', "se actualiza solo con lo nuevo")
    expect("Some(42.0)", "recibe los límites")
    status(12, 81)
    b.check(open(f"{OUT}/claude-limits").read().split()[1] == "42", "un dato atrasado no pisa al nuevo")
    send("key cmd+u", 0.3)
    b.shot("uso-panel")
    send("key cmd+u", 0.2)
    b.shot("uso-resumen")

    # El `claude` de la shell recibe nuestra status line, y solo cuando toca.
    os.makedirs(f"{OUT}/bin", exist_ok=True)
    fake = f"{OUT}/bin/claude"
    open(fake, "w").write(f'#!/bin/sh\nprintf "%s|" "$@" > {OUT}/args\n')
    os.chmod(fake, 0o755)
    send(rf"type path=({OUT}/bin $path)\n", 0.4)
    def args(cmd):
        open(f"{OUT}/args", "w").close()
        send(rf"type {cmd}\n", 0.7)
        return open(f"{OUT}/args").read()
    a = args("claude -c")
    b.check(a.startswith("--settings|{") and a.endswith("|-c|") and "--claude-status" in a, "claude lleva la status line", a)
    cmd = json.loads(a.split("|")[1])["statusLine"]["command"]
    r = subprocess.run(["sh", "-c", cmd], input="{}", text=True, capture_output=True, env={**os.environ, "BRISA_SUPPORT": OUT})
    b.check(r.returncode == 0 and r.stdout + r.stderr == "", "la orden funciona", str(r))
    a = args("claude mcp list")
    b.check(a == "mcp|list|", "las subórdenes no se tocan", a)
    open(f"{CFG}/settings.json", "w").write('{"statusLine": {}}')
    a = args("claude -c")
    b.check(a.startswith("--settings|{") and "statusLine" not in a and "--claude-hook done" in a, "respeta una status line propia", a)

    # Consulta directa: solo si el dato es viejo, y sin repetir.
    n = asked()
    reset = time.strftime("%b %d at %I:%M%p", time.localtime(time.time() + 7200)).replace(" 0", " ").replace("AM", "am").replace("PM", "pm")
    json.dump({"result": f"Current session: 66% used · resets {reset} (X/Y)\nCurrent week (all models): 82% used · resets {reset} (X/Y)"}, open(ANSWER, "w"))
    send("key cmd+u", 0.6); send("key cmd+u", 0.3)
    b.check(asked() == n, "con datos recientes no pregunta")
    def restart():
        """Vuelve a abrir con unos límites de hace casi 7 minutos."""
        old = open(f"{OUT}/claude-limits").read().split()
        open(f"{OUT}/claude-limits", "w").write(" ".join([str(int(time.time()) - 400), "10"] + old[2:]))
        b.app.kill(); b.app.wait()
        b.start(BRISA_SUPPORT=OUT, CLAUDE_CONFIG_DIR=CFG, BRISA_CLAUDE_BIN=f"{OUT}/claude-usage-bin")
        expect("prompt=true", "arranque")
    restart(); expect("Some(66.0)", "con uso nuevo y datos viejos pregunta sola")
    b.check(asked() == n + 1, "una sola vez", str(asked()))
    restart(); time.sleep(1.5)
    b.check(asked() == n + 1, "sin uso nuevo ni nadie mirando no pregunta")
    send("key cmd+u", 0.3); expect("Some(66.0)", "al abrir el panel se actualiza")
    b.check(asked() == n + 2, "con una sola consulta", str(asked()))
    b.shot("uso-actualizado")
    open(LOG, "a").write(line("nuevo", "claude-opus-5-6", 1000)); send(r"type true\n", 1.8)
    b.check(asked() == n + 2, "con uso nuevo espera 5 minutos")
finally:
    b.app.kill()
print("capturas en", OUT)
sys.exit(bool(b.fails))
