"""20 small real tasks for SeaDive, checked by what happened, not by what the model says.

    python bench/tasks.py path/to/seadive [--planner ollama:qwen3-vl:8b] [--only web1,screen2]

It makes its own folder, website and two test windows, and touches nothing else.
The screen tasks use the real mouse: leave it alone while they run.
"""
import argparse, http.server, json, os, pathlib, re, shutil, subprocess, sys, tempfile, threading, time, urllib.parse

ROOT = pathlib.Path(tempfile.gettempdir()) / "seadive-bench"
HOME, WORK, STATE = ROOT / "home", ROOT / "work", ROOT / "state.json"
got = []  # what the test website received

PAGES = {
    "/": '<h1>Coral Shop</h1><ul><li>Blue mug, 450 rupees <a href="/add?i=mug">Add blue mug</a><li>Red cap, 900 rupees <a href="/add?i=cap">Add red cap</a><li>Green bag, 2300 rupees <a href="/add?i=bag">Add green bag</a></ul><p><a href="/contact">Contact us</a> <a href="/hours">Opening hours</a> <a href="/news?p=1">News</a> <a href="/book">Book a table</a></p>',
    "/contact": '<h1>Contact</h1><form action="/send"><label>Name <input name="name"></label><br><label>Message <textarea name="message"></textarea></label><br><button>Submit form</button></form>',
    "/hours": "<h1>Opening hours</h1><table><tr><td>Monday to Thursday<td>9:00 to 18:00<tr><td>Friday<td>14:30 to 21:00<tr><td>Sunday<td>closed</table>",
    "/book": '<h1>Book a table</h1><form action="/booked"><label>City <select name="city"><option>Lahore<option>Karachi<option>Islamabad<option>Abbottabad</select></label><br><label><input type="checkbox" name="window"> Window seat</label><br><button>Book now</button></form>',
}
NEWS = {1: "Rain expected", 2: "New bridge opens", 3: "Museum finds a whale skeleton from 1893"}


class Site(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
        body = PAGES.get(u.path)
        if u.path == "/news":
            p = int(q.get("p", 1))
            nxt = f'<a href="/news?p={p + 1}">Next page</a>' if p < 3 else ""
            body = f"<h1>News, page {p}</h1><p>{NEWS.get(p, '')}</p>{nxt}"
        elif u.path in ("/add", "/send", "/booked"):
            got.append((u.path, q))
            body = f"<h1>Thank you</h1><p>Received: {', '.join(q.values())}</p><a href='/'>Back to the shop</a>"
        data = f"<!doctype html><meta charset=utf-8><title>Coral Shop</title>{body or 'not found'}".encode()
        self.send_response(200 if body else 404)
        self.send_header("content-type", "text/html")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


# Two windows with the same job: one with controls Windows can name, one that is only pixels.
FORMS = r"""
Add-Type -AssemblyName System.Windows.Forms
$s=@{clicks=@();text='';check=$false}; function save { $s | ConvertTo-Json -Compress | Set-Content -Encoding utf8 $env:BENCH_STATE }
$f=New-Object Windows.Forms.Form; $f.Text='Reef Test'; $f.Width=620; $f.Height=420; $f.TopMost=$true; $f.StartPosition='CenterScreen'
$t=New-Object Windows.Forms.TextBox; $t.AccessibleName='Your name'; $t.SetBounds(150,40,300,28); $l=New-Object Windows.Forms.Label; $l.Text='Your name'; $l.SetBounds(40,43,100,24)
$t.Add_TextChanged({$s.text=$t.Text; save}); $c=New-Object Windows.Forms.CheckBox; $c.Text='Remember me'; $c.SetBounds(150,90,200,28); $c.Add_CheckedChanged({$s.check=$c.Checked; save})
$f.Controls.AddRange(@($l,$t,$c)); $x=40
foreach($n in 'Start','Archive','Refresh','Help'){ $b=New-Object Windows.Forms.Button; $b.Text=$n; $b.SetBounds($x,160,120,40); $b.Add_Click({$s.clicks+=$this.Text; save}.GetNewClosure()); $f.Controls.Add($b); $x+=135 }
save; [void]$f.ShowDialog()
"""
TK = r"""
import json, os, tkinter as tk
s = {"clicks": [], "text": "", "check": False}
def save(): json.dump(s, open(os.environ["BENCH_STATE"], "w"))
def hit(n): s["clicks"].append(n); save()
r = tk.Tk(); r.title("Reef Pixels"); r.geometry("620x420+420+260"); r.attributes("-topmost", True)
v = tk.StringVar(); v.trace_add("write", lambda *a: (s.update(text=v.get()), save()))
tk.Label(r, text="City", font=("Segoe UI", 12)).place(x=40, y=40); tk.Entry(r, textvariable=v, font=("Segoe UI", 12)).place(x=150, y=40, width=300)
for i, (n, c) in enumerate([("Fish", "#2f80ed"), ("Crab", "#eb5757"), ("Turtle", "#27ae60"), ("Whale", "#8e44ad")]):
    tk.Button(r, text=n, bg=c, fg="white", font=("Segoe UI", 12), command=lambda n=n: hit(n)).place(x=40 + 135 * i, y=130, width=120, height=44)
tk.Button(r, text="?", font=("Segoe UI", 8), command=lambda: hit("small")).place(x=570, y=380, width=22, height=22)
save(); r.mainloop()
"""

srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)  # any free port
SITE = f"http://127.0.0.1:{srv.server_port}"


def state():
    try:
        return json.loads(STATE.read_text(encoding="utf-8-sig"))
    except Exception:
        return {"clicks": [], "text": "", "check": False}


def said(out, *words):
    out = out.lower().replace(",", "")
    return all(w in out for w in words)


def file(name):
    p = WORK / name
    return p.read_text(encoding="utf-8-sig", errors="replace") if p.is_file() else ""


WEB = f" The shop website is {SITE}"
T = [
    ("file1", "bg", "Create a folder called reports and in it a file hello.txt that says: SeaDive was here", lambda o: "seadive was here" in file("reports/hello.txt").lower()),
    ("file2", "bg", "Read notes.txt and tell me the phone number of the plumber", lambda o: said(o, "0992-555123") or said(o, "0992555123")),
    ("file3", "bg", "Which month has the highest sales in sales.csv? Tell me the month and the number", lambda o: said(o, "august", "9120")),
    ("file4", "bg", "Rename old-name.txt to new-name.txt", lambda o: (WORK / "new-name.txt").exists() and not (WORK / "old-name.txt").exists()),
    ("file5", "bg", "notes.txt mein electrician ka number kya hai? Mujhe batao", lambda o: said(o, "0992-777888") or said(o, "0992777888")),
    ("web1", "bg", "How much does the green bag cost?" + WEB, lambda o: said(o, "2300")),
    ("web2", "bg", "When does the shop open on Friday?" + WEB, lambda o: said(o, "14:30") or said(o, "2:30")),
    ("web3", "bg", "Add the red cap to the basket." + WEB, lambda o: got == [("/add", {"i": "cap"})]),
    ("web4", "bg", "Use the contact form to send the message 'Do you deliver?' with the name Ayesha." + WEB, lambda o: len(got) == 1 and got[0][1].get("name") == "Ayesha" and "do you deliver" in got[0][1].get("message", "").lower()),
    ("web5", "bg", "Book a table in Abbottabad with a window seat." + WEB, lambda o: len(got) == 1 and got[0][1] == {"city": "Abbottabad", "window": "on"}),
    ("web6", "bg", "Find the news about a whale and tell me which year the skeleton is from." + WEB, lambda o: said(o, "1893")),
    ("web7", "bg", "Basket mein blue mug aur green bag dono daalo." + WEB, lambda o: sorted(g[1].get("i", "") for g in got) == ["bag", "mug"]),
    ("web8", "bg", "What do a blue mug and a red cap cost together? Tell me the total." + WEB, lambda o: said(o, "1350")),
    ("win1", "forms", "In the Reef Test window, click Archive once", lambda o: state()["clicks"] == ["Archive"]),
    ("win2", "forms", "In the Reef Test window, type Sana into the name field", lambda o: state()["text"] == "Sana"),
    ("win3", "forms", "In the Reef Test window, tick Remember me and then click Start", lambda o: state()["check"] is True and state()["clicks"] == ["Start"]),
    ("pix1", "tk", "In the Reef Pixels window, click the green Turtle button once", lambda o: state()["clicks"] == ["Turtle"]),
    ("pix2", "tk", "In the Reef Pixels window, type Murree into the City field", lambda o: state()["text"] == "Murree"),
    ("pix3", "tk", "In the Reef Pixels window, click the very small button with a question mark in the bottom right corner", lambda o: state()["clicks"] == ["small"]),
    ("pix4", "tk", "Reef Pixels window mein Whale wala button dabao", lambda o: state()["clicks"] == ["Whale"]),
]


def main():
    a = argparse.ArgumentParser()
    a.add_argument("seadive")
    a.add_argument("--planner", default="ollama:qwen3-vl:8b")
    a.add_argument("--only", default="")
    a.add_argument("--timeout", type=int, default=240)
    a = a.parse_args()
    shutil.rmtree(ROOT, ignore_errors=True)
    HOME.mkdir(parents=True)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    rows = []
    for name, where, task, ok in T:
        if a.only and name not in a.only.split(","):
            continue
        shutil.rmtree(WORK, ignore_errors=True)
        WORK.mkdir(parents=True)
        (WORK / "notes.txt").write_text("Plumber: 0992-555123\nElectrician: 0992-777888\nMilk: every Tuesday\n")
        (WORK / "sales.csv").write_text("month,sales\nJune,4100\nJuly,7750\nAugust,9120\nSeptember,8800\n")
        (WORK / "old-name.txt").write_text("x")
        got.clear()
        STATE.unlink(missing_ok=True)
        cfg = f"workdir = {json.dumps(str(WORK))}\nbackground = {str(where == 'bg').lower()}\nbrowser_port = 9555\nmemory = false\naudit = false\n"
        (HOME / "config.toml").write_text(cfg)
        env = {**os.environ, "SEADIVE_HOME": str(HOME), "BENCH_STATE": str(STATE), "SEADIVE_LOG": "warn"}
        win = None
        if where == "forms" and os.name == "nt":
            win = subprocess.Popen(["powershell", "-NoProfile", "-STA", "-Command", FORMS], env=env, creationflags=0x08000000)
        elif where in ("forms", "tk"):
            if where == "forms":
                continue
            win = subprocess.Popen([sys.executable, "-c", TK], env=env)
        if win:
            time.sleep(3)
        t0 = time.time()
        try:
            cmd = [a.seadive, "run", "-p", a.planner, "--autonomy", "balanced", "--max-steps", "14", task]
            p = subprocess.run(cmd, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=a.timeout)
            out, log = p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")
        except subprocess.TimeoutExpired as e:
            out, log = "", (e.stderr or b"").decode("utf-8", "replace") + "\nTIMEOUT"
        dt = time.time() - t0
        time.sleep(0.5)
        try:
            good = bool(ok(out))
        except Exception:
            good = False
        if win:
            win.kill()
        log = re.sub(r"\x1b\[[0-9;]*m", "", log)
        (ROOT / f"{name}.log").write_text(f"{task}\n\n{log}\n--- said:\n{out}\n--- state: {state()} got: {got}\n", encoding="utf-8")
        steps = len(re.findall(r"step \d+: thinking", log))
        rows.append((name, good, steps, dt))
        print(f"{'ok ' if good else 'NO '} {name:6} {steps:2} steps {dt:6.1f} s  {task[:70]}", flush=True)
    n = sum(r[1] for r in rows)
    print(f"\n{n} of {len(rows)} done, {sum(r[3] for r in rows) / max(1, len(rows)):.0f} s each on average, {a.planner}")
    (ROOT / "result.json").write_text(json.dumps([dict(zip(("task", "ok", "steps", "seconds"), r)) for r in rows]))


main()
