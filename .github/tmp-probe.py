import ctypes, json, os, shutil, subprocess, sys, tempfile, threading, time, traceback
from ctypes import wintypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(".harness").resolve()))
from markturbo_tools.native.evidence import credential_target
from markturbo_tools.native.goal07_provider import _question_id
from PIL import ImageGrab
from pywinauto import Desktop

import hashlib

sys.stdout.reconfigure(encoding="utf-8")
sys.stderr.reconfigure(encoding="utf-8")
user32 = ctypes.windll.user32
user32.SetProcessDPIAware()
OUT = Path("out").resolve()
OUT.mkdir(exist_ok=True)
HASHES = {n: hashlib.sha256((OUT / f"{n}.exe").read_bytes()).hexdigest() for n in ("base", "tsx")}
print("sha256", HASHES, flush=True)
if HASHES["base"] == HASHES["tsx"]:
    sys.exit("base and tsx are the same executable")
FAILED = []
SOURCE = "# Plan\n\nShip the alpha build.\n\nThe owner is beta.\n"
QUESTIONS = [
    ("Which build should ship first?", "high", "The first build decides the rollout."),
    ("Who owns the follow-up work?", "medium", "Ownership changes accountability."),
    ("Which rollout detail stays open?", "low", "An open detail changes the evidence."),
]


def review():
    return json.dumps({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "Ship the alpha build with a named owner. 发布 alpha 版本。",
            "relevant_context": ["A short plan"], "constraints": ["No downtime"], "non_goals": [],
            "expected_deliverable": "A release", "success_evidence": ["It runs"],
            "inferred_assumptions": [], "unresolved_decisions": [],
        },
        "findings": [
            {"kind": "inference", "text": "The build is not identified.",
             "anchor": {"kind": "document_quote", "quote": "alpha build"}},
            {"kind": "source", "text": "beta", "anchor": {"kind": "document_quote", "quote": "beta"}},
        ],
        "clarification_questions": [{"question": q, "priority": p, "impact": i} for q, p, i in QUESTIONS],
    })


def edit(old, new):
    start = SOURCE.encode().find(old.encode())
    return {"range": {"start": start, "end": start + len(old)}, "expected_source": old, "replacement": new}


def revision():
    rank = {"high": 1, "medium": 2, "low": 3}
    coverage = [
        {"question_index": n, "question_id": _question_id(n, q, rank[p], i),
         "status": {"kind": "represented", "change_ids": [0]} if n == 0 else {"kind": "not_addressed"}}
        for n, (q, p, i) in enumerate(QUESTIONS)
    ]
    return json.dumps({
        "schema_version": "revision-v1",
        "groups": [
            {"rationale": "Name the build that ships.", "edits": [edit("alpha build", "signed release build")]},
            {"rationale": "Name the owner.", "edits": [edit("owner is beta", "owner is the release team")]},
        ],
        "question_coverage": coverage,
    })


class Provider:
    def __init__(self, bad):
        self.count, self.bad = 0, bad
        provider = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                self.rfile.read(int(self.headers["content-length"]))
                n, provider.count = provider.count, provider.count + 1
                if n == 0:
                    time.sleep(6)
                content = "not json" if provider.bad else (review() if n == 0 else revision())
                stream = n > 0
                kind, part = ("chat.completion.chunk", "delta") if stream else ("chat.completion", "message")
                text = json.dumps({"id": "x", "object": kind, "created": 1, "model": "review-model", "choices": [
                    {"index": 0, part: {"role": "assistant", "content": content}, "finish_reason": "stop"}]})
                body = (f"data: {text}\n\ndata: [DONE]\n\n" if stream else text).encode()
                self.send_response(200)
                self.send_header("content-type", "text/event-stream" if stream else "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}/v1/"


KEYS = {"ctrl": 0x11, "enter": 0x0D, "j": 0x4A, "k": 0x4B, "r": 0x52, "a": 0x41, "esc": 0x1B, "x": 0x58}


def key(name, up=False):
    user32.keybd_event(KEYS[name], 0, 2 if up else 0, 0)


def tap(*names):
    for name in names:
        key(name)
    for name in reversed(names):
        key(name, True)
    time.sleep(0.5)


class App:
    def __init__(self, exe, theme, language, width, provider, tag):
        self.tag = tag
        self.dir = Path(tempfile.mkdtemp())
        config = self.dir / "config"
        config.mkdir()
        lines = [f'theme = "{theme}"', f'language = "{language}"']
        env = dict(os.environ, MARKTURBO_CONFIG_DIR=str(config), MARKTURBO_DATA_DIR=str(self.dir / "data"),
                   CODEX_HOME=str(self.dir / "codex"))
        env.pop("OPENAI_API_KEY", None)
        if provider:
            lines += ['model-provider = "openai-chat"', 'model-name = "review-model"',
                      f'model-base-url = "{provider.url}"',
                      f'model-environment-key-identity = "{credential_target(provider.url, "openai-chat")}"']
            env["OPENAI_API_KEY"] = "loopback-test-key"
        (config / "settings.toml").write_text("\n".join(lines) + "\n", encoding="utf-8")
        document = self.dir / "plan.md"
        document.write_text(SOURCE, encoding="utf-8", newline="\n")
        self.process = subprocess.Popen([exe, str(document)], env=env)
        time.sleep(10)
        self.hwnd = self.find_window()
        user32.SetWindowPos(self.hwnd, 0, 0, 0, width, 760, 0x0040)
        user32.SetForegroundWindow(self.hwnd)
        self.window = Desktop(backend="uia").window(handle=self.hwnd).wrapper_object()
        time.sleep(2)

    def find_window(self):
        found = []
        proc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

        def each(hwnd, _):
            pid = wintypes.DWORD()
            user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
            if pid.value == self.process.pid and user32.IsWindowVisible(hwnd) and user32.GetWindowTextLengthW(hwnd):
                found.append(hwnd)
            return True

        user32.EnumWindows(proc(each), 0)
        return found[0]

    def elements(self):
        return [e.element_info for e in self.window.descendants()]

    def element(self, automation_id):
        for e in self.window.descendants():
            if e.element_info.automation_id == automation_id:
                return e
        raise RuntimeError(f"missing {automation_id}")

    def press(self, automation_id):
        self.element(automation_id).invoke()
        time.sleep(1)

    def park(self):
        rect = self.window.element_info.rectangle
        user32.SetCursorPos(rect.left + 60, rect.bottom - 20)

    def shot(self, state):
        self.park()
        time.sleep(0.6)
        rect = self.window.element_info.rectangle
        lines = []
        for info in self.elements():
            r = info.rectangle
            lines.append(f"{info.automation_id}|{info.control_type}|{info.name}|{info.enabled}|"
                         f"{r.left - rect.left},{r.top - rect.top} {r.width()}x{r.height()}")
        name = f"{self.tag}-{state}"
        (OUT / f"{name}.txt").write_text("\n".join(lines), encoding="utf-8")
        ImageGrab.grab((rect.left, rect.top, rect.right, rect.bottom), all_screens=True).save(OUT / f"{name}.png")

    def send_consent(self):
        time.sleep(2)
        key("ctrl")
        key("enter")
        time.sleep(2.6)
        key("enter", True)
        key("ctrl", True)

    def close(self):
        self.process.kill()
        self.process.wait()
        time.sleep(1)
        shutil.rmtree(self.dir, ignore_errors=True)


def to_result(app, loading=False):
    tap("ctrl", "enter")
    app.send_consent()
    time.sleep(3)
    if loading:
        app.shot("loading")
    time.sleep(8)


def flow(app):
    to_result(app, loading=True)
    app.shot("result")
    app.press("review-all-fields")
    app.shot("fields")
    app.press("review-all-fields")
    field = app.element("review-answer-input")
    field.set_focus()
    time.sleep(0.5)
    for _ in range(3):
        tap("x")
    app.shot("typing")
    tap("enter")
    time.sleep(3)
    app.shot("answered")
    app.press("review-skip")
    app.press("review-skip")
    time.sleep(3)
    app.shot("done")
    tap("j")
    time.sleep(3)
    app.shot("docked")
    tap("j")
    time.sleep(3)
    app.shot("docked2")
    app.press("review-prepare")
    app.send_consent()
    time.sleep(6)
    app.shot("proposal")
    tap("k")
    app.press("revision-accept")
    time.sleep(3)
    app.shot("accepted")
    tap("r")
    time.sleep(3)
    app.shot("decided")
    tap("k")
    time.sleep(2)
    app.shot("reading-back")


def stale(app):
    to_result(app)
    for info in app.window.descendants():
        if info.element_info.name == "Markdown source":
            info.set_focus()
            break
    time.sleep(0.5)
    tap("x")
    time.sleep(3)
    app.shot("stale")


def cancelled(app):
    tap("ctrl", "enter")
    time.sleep(2)
    app.shot("waiting")
    app.send_consent()
    time.sleep(1)
    app.press("review-cancel")
    time.sleep(3)
    app.shot("cancelled")


def blocked(app):
    to_result(app)
    app.press("review-prepare")
    app.send_consent()
    time.sleep(6)
    for info in app.window.descendants():
        if info.element_info.name == "Markdown source":
            info.set_focus()
            break
    time.sleep(0.5)
    tap("ctrl", "a")
    tap("x")
    time.sleep(3)
    app.shot("blocked")


def unset(app):
    tap("ctrl", "enter")
    time.sleep(3)
    app.shot("unavailable")


def failure(app):
    to_result(app)
    app.shot("failure")


RUNS = [
    ("light", "en-us", 1280, flow), ("light", "en-us", 1280, stale), ("light", "en-us", 1280, unset),
    ("light", "en-us", 1280, failure), ("dark", "en-us", 1280, flow), ("dark", "en-us", 1280, stale),
    ("light", "zh-cn", 1280, flow), ("light", "zh-cn", 1280, unset), ("dark", "en-us", 900, flow),
    ("light", "en-us", 1280, cancelled), ("dark", "en-us", 1280, cancelled), ("light", "en-us", 1280, blocked),
    ("dark", "en-us", 1280, blocked),
]
for theme, language, width, scenario in RUNS:
    for exe in ("base", "tsx"):
        tag = f"{theme}-{language}-{width}-{scenario.__name__}-{exe}"
        provider = None if scenario is unset else Provider(scenario is failure)
        app = None
        try:
            app = App(str(OUT / f"{exe}.exe"), theme, language, width, provider, tag)
            scenario(app)
            print(f"ok {tag}", flush=True)
        except Exception:
            print(f"FAILED {tag}", flush=True)
            FAILED.append(tag)
            traceback.print_exc()
            if app:
                app.shot("error")
        finally:
            for name in KEYS:
                key(name, True)
            if app:
                app.close()

import difflib
from PIL import Image, ImageChops

for base in sorted(OUT.glob("*-base-*.txt")):
    tsx = Path(str(base).replace("-base-", "-tsx-"))
    label = base.stem.replace("-base-", " ")
    if not tsx.exists():
        print(f"== {label}: no tsx dump")
        continue
    a, b = (p.read_text(encoding="utf-8").splitlines() for p in (base, tsx))
    diff = [l for l in difflib.unified_diff(a, b, lineterm="", n=0) if not l.startswith(("@@", "---", "+++"))]
    x, y = (Image.open(p.with_suffix(".png")).convert("RGB") for p in (base, tsx))
    if x.size != y.size:
        pixels = f"size {x.size} vs {y.size}"
    else:
        delta = ImageChops.difference(x, y)
        count = sum(1 for p in delta.getdata() if p != (0, 0, 0))
        pixels = f"{count} px differ {delta.getbbox()}"
    print(f"== {label}: {len(a)}/{len(b)} elements, {len(diff)} UIA diff lines, {pixels}")
    for line in diff[:60]:
        print("   ", line)
print("sha256", HASHES)
if FAILED:
    sys.exit(f"failed scenarios: {FAILED}")
